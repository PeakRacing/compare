//! Public GPUI Kit alignment and input-geometry probe. Runs only on the GPUI
//! test platform, without changing the production editor or its document.

fn main() {
    eprintln!("Run this probe with cargo test --release --example aligned_host");
}

#[cfg(test)]
extern crate gpui_kit as gpui;

#[cfg(test)]
#[path = "../src/alignment_rows.rs"]
mod alignment_rows;

#[cfg(test)]
#[path = "aligned_host/input_bridge.rs"]
mod input_bridge;

#[cfg(test)]
mod probe {
    use std::{cell::RefCell, collections::HashMap, fs, ops::Range, rc::Rc};

    use super::alignment_rows::AlignedRows;
    use ccmp_service::{
        AppState, DocView, DocumentVersion, LoadTextOptions, MergePane, PairOptions, PairSide,
        Utf8Edit, open_pair, open_triple,
    };
    use editor_rope::extra::esoterica::ropes_are_instances;
    use gpui_kit::{
        AnyElement, App, Bounds, Context, Element, ElementId, GlobalElementId, InspectorElementId,
        IntoElement, LayoutId, ParentElement, Pixels, Point, Render, Size, Styled, TestAppContext,
        Window,
        base::text::editor_host::{
            BlockNode, FlowPosition, InlineNode, LeafGeometry, Paragraph, RenderContext,
            collect_leaf_geometry,
        },
        component::input::{Rope, RopeExt},
        div, point, px, rgb, size,
    };

    pub(super) const ROW_HEIGHT: Pixels = px(22.);
    pub(super) const WIDTH: Pixels = px(240.);
    pub(super) const PAGE: usize = 10;

    // Low two bits identify the lane. Diff/document lines are bounded by u32.
    fn key(side: usize, line: usize) -> u64 {
        (line as u64) << 2 | side as u64
    }

    struct Frame {
        origin: Point<Pixels>,
        top: usize,
        stamp: u64,
        viewport: Size<Pixels>,
        scale: f32,
        leaves: HashMap<u64, LeafGeometry>,
    }

    pub(super) struct Host<const N: usize> {
        rows: AlignedRows<N>,
        text: [Rope; N],
        versions: [DocumentVersion; N],
        top: usize,
        stamp: u64,
        frame: Rc<RefCell<Option<Frame>>>,
    }

    impl<const N: usize> Host<N> {
        pub(super) fn new(
            docs: [DocView; N],
            changes: impl IntoIterator<Item = [Range<u32>; N]>,
            top: usize,
        ) -> Self {
            let versions = docs.each_ref().map(|doc| DocumentVersion::from(&doc.meta));
            let text = docs.map(|doc| Rope::from(doc.text.as_str()));
            let line_counts = text.each_ref().map(RopeExt::lines_len);
            let rows = AlignedRows::new(line_counts, changes).expect("valid diff");
            Self {
                rows,
                text,
                versions,
                top,
                stamp: 0,
                frame: Default::default(),
            }
        }

        pub(super) fn follow_editor(&mut self, side: usize, text: Rope) -> bool {
            if ropes_are_instances(&self.text[side], &text) {
                return false;
            }
            self.text[side] = text;
            self.stamp += 1;
            true
        }

        fn frame_matches(&self, frame: &Frame, window: &Window) -> bool {
            frame.top == self.top
                && frame.stamp == self.stamp
                && frame.viewport == window.viewport_size()
                && frame.scale == window.scale_factor()
        }

        pub(super) fn pane_bounds(&self, side: usize, window: &Window) -> Option<Bounds<Pixels>> {
            let frame = self.frame.borrow();
            let frame = frame
                .as_ref()
                .filter(|frame| self.frame_matches(frame, window))?;
            Some(Bounds::new(
                frame.origin + point(WIDTH * side, px(0.)),
                size(WIDTH, ROW_HEIGHT * PAGE),
            ))
        }

        pub(super) fn native_index(
            &self,
            side: usize,
            at: Point<Pixels>,
            text: &Rope,
            window: &Window,
        ) -> Option<usize> {
            if !ropes_are_instances(&self.text[side], text)
                || !self.pane_bounds(side, window)?.contains(&at)
            {
                return None;
            }
            let (document, offset) = self.hit(at)?;
            (document == self.versions[side]).then(|| text.byte_to_utf16_idx(offset))
        }

        pub(super) fn native_bounds(
            &self,
            side: usize,
            range: Range<usize>,
            text: &Rope,
            window: &Window,
        ) -> Option<Bounds<Pixels>> {
            let bytes = self.native_byte_range(side, text, range)?;
            let frame = self.frame.borrow();
            let frame = frame
                .as_ref()
                .filter(|frame| self.frame_matches(frame, window))?;
            let start = text.offset_to_point(bytes.start);
            let end = text.offset_to_point(bytes.end);
            let leaf = frame.leaves.get(&key(side, start.row))?;
            let end = if start.row == end.row {
                end.column
            } else {
                leaf.len()
            };
            Some(leaf_rect(leaf, start.column..end))
        }

        pub(super) fn selection_bounds(
            &self,
            side: usize,
            range: Range<usize>,
            text: &Rope,
            window: &Window,
        ) -> Vec<Bounds<Pixels>> {
            let Some(bytes) = self.native_byte_range(side, text, range) else {
                return Vec::new();
            };
            let frame = self.frame.borrow();
            let Some(frame) = frame
                .as_ref()
                .filter(|frame| self.frame_matches(frame, window))
            else {
                return Vec::new();
            };
            // Iterate the painted part only; a select-all must not walk the
            // entire document or produce rectangles for the alignment gaps.
            (frame.top..frame.top.saturating_add(PAGE).min(self.rows.len()))
                .filter_map(|row| {
                    let line = self.rows.logical(side, row)?;
                    let start = text.line_start_offset(line);
                    let next = text.line_start_offset(line + 1);
                    let from = bytes.start.max(start);
                    let to = bytes.end.min(next);
                    if from >= to {
                        return None;
                    }
                    let leaf = frame.leaves.get(&key(side, line))?;
                    Some(leaf_rect(
                        leaf,
                        (from - start).min(leaf.len())..(to - start).min(leaf.len()),
                    ))
                })
                .collect()
        }

        fn native_byte_range(
            &self,
            side: usize,
            text: &Rope,
            range: Range<usize>,
        ) -> Option<Range<usize>> {
            if !ropes_are_instances(&self.text[side], text)
                || range.start > range.end
                || range.end > text.byte_to_utf16_idx(text.len())
            {
                return None;
            }
            let start = text.utf16_to_byte_idx(range.start);
            let end = text.utf16_to_byte_idx(range.end);
            // Do not invent a caret in the middle of a surrogate pair.
            (text.byte_to_utf16_idx(start) == range.start
                && text.byte_to_utf16_idx(end) == range.end)
                .then_some(start..end)
        }

        fn hit(&self, at: Point<Pixels>) -> Option<(DocumentVersion, usize)> {
            let frame = self.frame.borrow();
            let frame = frame
                .as_ref()
                .filter(|frame| frame.top == self.top && frame.stamp == self.stamp)?;
            let p = at - frame.origin;
            if p.x < px(0.) || p.x >= WIDTH * N || p.y < px(0.) || p.y >= ROW_HEIGHT * PAGE {
                return None;
            }
            let side = (p.x / WIDTH) as usize;
            let row = self.top + (p.y / ROW_HEIGHT) as usize;
            let line = self.rows.logical(side, row)?;
            let leaf = frame.leaves.get(&key(side, line))?;
            let offset =
                self.text[side].line_start_offset(line) + leaf.caret_for_position(at).index;
            Some((self.versions[side], offset))
        }
    }

    fn leaf_rect(leaf: &LeafGeometry, bytes: Range<usize>) -> Bounds<Pixels> {
        let from = leaf.position_for_index(bytes.start);
        let to = leaf.position_for_index(bytes.end);
        Bounds::new(
            point(from.x.min(to.x), from.y),
            size((to.x - from.x).abs().max(px(1.)), leaf.caret_height()),
        )
    }

    impl<const N: usize> Render for Host<N> {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let context = RenderContext::from_app(cx).with_body_font_size(px(14.));
            let mut grid = div().flex().w(WIDTH * N).h(ROW_HEIGHT * PAGE);
            for side in 0..N {
                let mut pane = div().flex().flex_col().w(WIDTH).flex_shrink_0();
                // A change to the line topology needs a fresh comparison.
                // Never use positions from the previous alignment for it.
                if self.text[side].lines_len() != self.rows.line_count(side) {
                    grid = grid.child(pane);
                    continue;
                }
                for row in self.top..self.top.saturating_add(PAGE).min(self.rows.len()) {
                    let mut item = div()
                        .h(ROW_HEIGHT)
                        .w_full()
                        .flex_shrink_0()
                        .overflow_hidden();
                    if let Some(line) = self.rows.logical(side, row) {
                        let mut paragraph = Paragraph::default().with_leaf_key(key(side, line));
                        paragraph.push(InlineNode::new(
                            self.text[side].slice_line(line).to_string(),
                        ));
                        let block = BlockNode::Paragraph(paragraph);
                        item = item.child(block.render_with_id(
                            ("alignment-leaf", key(side, line)),
                            FlowPosition::at(&[&block], 0, true),
                            &context,
                            window,
                            cx,
                        ));
                    } else {
                        item = item.bg(rgb(0xdceee7));
                    }
                    pane = pane.child(item);
                }
                grid = grid.child(pane);
            }
            Capture {
                child: Some(
                    grid.font_family("Consolas")
                        .text_size(px(14.))
                        .line_height(ROW_HEIGHT)
                        .whitespace_nowrap()
                        .into_any_element(),
                ),
                top: self.top,
                stamp: self.stamp,
                out: self.frame.clone(),
            }
        }
    }

    struct Capture {
        child: Option<AnyElement>,
        top: usize,
        stamp: u64,
        out: Rc<RefCell<Option<Frame>>>,
    }

    impl IntoElement for Capture {
        type Element = Self;
        fn into_element(self) -> Self {
            self
        }
    }

    impl Element for Capture {
        type RequestLayoutState = AnyElement;
        type PrepaintState = ();
        fn id(&self) -> Option<ElementId> {
            None
        }
        fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
            None
        }

        fn request_layout(
            &mut self,
            _: Option<&GlobalElementId>,
            _: Option<&InspectorElementId>,
            window: &mut Window,
            cx: &mut App,
        ) -> (LayoutId, AnyElement) {
            let mut child = self.child.take().expect("layout called once");
            (child.request_layout(window, cx), child)
        }

        fn prepaint(
            &mut self,
            _: Option<&GlobalElementId>,
            _: Option<&InspectorElementId>,
            bounds: Bounds<Pixels>,
            child: &mut AnyElement,
            window: &mut Window,
            cx: &mut App,
        ) {
            let (_, leaves) = collect_leaf_geometry(HashMap::new(), || child.prepaint(window, cx));
            *self.out.borrow_mut() = Some(Frame {
                origin: bounds.origin,
                top: self.top,
                stamp: self.stamp,
                viewport: window.viewport_size(),
                scale: window.scale_factor(),
                leaves,
            });
        }

        fn paint(
            &mut self,
            _: Option<&GlobalElementId>,
            _: Option<&InspectorElementId>,
            _: Bounds<Pixels>,
            child: &mut AnyElement,
            _: &mut (),
            window: &mut Window,
            cx: &mut App,
        ) {
            child.paint(window, cx);
        }
    }

    #[gpui_test_core::test]
    fn pair_aligns_real_leaves_near_line_100000_and_applies_a_versioned_unicode_edit(
        cx: &mut TestAppContext,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let paths = ["left.txt", "right.txt"].map(|f| temp.path().join(f));
        let count = 99_980;
        let prefix = "共同\n".repeat(count);
        let left = format!("\u{feff}{prefix}结束🧪\r\n");
        let right = format!("{prefix}插入1\n插入2\n结束🧪\n");
        fs::write(&paths[0], &left).unwrap();
        fs::write(&paths[1], &right).unwrap();
        let state = AppState::new();
        let pair = open_pair(
            &state,
            paths.each_ref().map(|p| p.as_path()),
            LoadTextOptions::default(),
            PairOptions::default(),
            None,
        )
        .unwrap();
        assert_eq!(pair.chunks.len(), 1);
        let change = |chunk: &ccmp_service::ChunkView| PairSide::ALL.map(|side| chunk.lines(side));
        let host = Host::new(
            [pair.left, pair.right],
            pair.chunks.iter().map(change),
            count - 3,
        );
        assert_eq!(host.rows.segment_count(), 3);
        assert!(host.rows.has_padding());
        assert_eq!(host.rows.change(0), Some(count..count + 2));
        assert_eq!(host.rows.visible_changes(count - 3..count + 7, None), 0..1);
        assert_eq!(host.rows.following_line(0, count + 1), Some(count));
        assert_eq!(host.rows.visual(0, count), host.rows.visual(1, count + 2));
        assert_eq!(host.rows.logical(0, count), None);
        assert_eq!(host.rows.logical(1, count), Some(count));
        assert_eq!(
            host.rows.visual(0, count + 1),
            host.rows.visual(1, count + 3)
        );

        cx.update(gpui_kit::init);
        let (view, vcx) = cx.add_window_view(|_, _| host);
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let (revision, offset) = vcx.update(|_, cx| {
            let host = view.read(cx);
            let frame = host.frame.borrow();
            let f = frame.as_ref().unwrap();
            assert!(f.leaves.len() <= PAGE * 2 && !f.leaves.contains_key(&key(0, count - 4)));
            let left_leaf = &f.leaves[&key(0, count)];
            let right_leaf = &f.leaves[&key(1, count + 2)];
            let index = "结束".len();
            let caret = left_leaf.position_for_index(index);
            assert_eq!(caret.y, right_leaf.position_for_index(index).y);
            assert_eq!(left_leaf.len(), "结束🧪".len());
            assert!(left_leaf.caret_height() > px(0.));
            assert!(
                host.hit(f.origin + point(px(3.), ROW_HEIGHT * 3 + px(2.)))
                    .is_none()
            );
            host.hit(caret + point(px(0.), px(2.))).unwrap()
        });
        assert_eq!(offset, prefix.len() + "结束".len());
        let edit = [Utf8Edit {
            from: offset,
            to: offset,
            insert: "中".into(),
        }];
        let updated = state
            .apply_utf8_edits(revision.id, revision.version, &edit)
            .unwrap();
        assert!(updated.applied);
        assert!(state.text(revision.id).unwrap().ends_with("结束中🧪\n"));
        assert!(
            !state
                .apply_utf8_edits(revision.id, revision.version, &edit)
                .unwrap()
                .applied
        );
        assert_eq!(fs::read(&paths[0]).unwrap(), left.as_bytes());
        assert_eq!(fs::read(&paths[1]).unwrap(), right.as_bytes());
        let saved = state
            .save_version(revision.id, Some(updated.version), None, false)
            .unwrap();
        assert!(!saved.dirty);
        assert_eq!(
            fs::read(&paths[0]).unwrap(),
            format!("\u{feff}{prefix}结束中🧪\r\n").as_bytes()
        );
        assert_eq!(fs::read(&paths[1]).unwrap(), right.as_bytes());
    }

    #[gpui_test_core::test]
    fn three_way_alignment_has_gaps_without_carets_and_keeps_real_empty_rows(
        cx: &mut TestAppContext,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let paths = ["local.txt", "result.txt", "remote.txt"].map(|f| temp.path().join(f));
        for (path, text) in
            paths
                .iter()
                .zip(["前\n本地1\n本地2\n尾\n", "前\n尾\n", "前\n远端\n尾\n"])
        {
            fs::write(path, text).unwrap();
        }
        let state = AppState::new();
        let triple = open_triple(
            &state,
            paths.each_ref().map(|p| p.as_path()),
            LoadTextOptions::default(),
            false,
            None,
        )
        .unwrap();
        let host = Host::new(
            [triple.local, triple.merged, triple.remote],
            triple.chunks.iter().map(|chunk| {
                [MergePane::Local, MergePane::Result, MergePane::Remote]
                    .map(|side| chunk.lines(side))
            }),
            0,
        );
        let lines = [3, 1, 2];
        let row = host.rows.visual(0, lines[0]);
        assert_eq!(row, host.rows.visual(1, lines[1]));
        assert_eq!(row, host.rows.visual(2, lines[2]));

        cx.update(gpui_kit::init);
        let (view, vcx) = cx.add_window_view(|_, _| host);
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        vcx.update(|_, cx| {
            let host = view.read(cx);
            let frame = host.frame.borrow();
            let f = frame.as_ref().unwrap();
            let y = f.leaves[&key(0, lines[0])].bounds().origin.y;
            for (side, line) in lines.into_iter().enumerate() {
                assert_eq!(f.leaves[&key(side, line)].bounds().origin.y, y);
                let final_row = &f.leaves[&key(side, line + 1)];
                assert!(final_row.is_empty());
                assert_eq!(final_row.bounds().origin.y, y + ROW_HEIGHT);
            }
            assert!(
                host.hit(f.origin + point(WIDTH + px(2.), ROW_HEIGHT + px(2.)))
                    .is_none()
            );
        });
    }
}
