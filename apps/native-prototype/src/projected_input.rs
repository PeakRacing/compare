//! Both comparison presentations send input to the mounted native editor.
//! The aligned view supplies its own geometry for IME and text services.

use std::{cell::RefCell, ops::Range, rc::Rc};

use gpui_kit::{
    App, Bounds, ClipboardItem, ElementInputHandler, Entity, InputHandler, Pixels, Point,
    TextInputConfiguration, UTF16Selection, Window,
    component::input::{EditorState, Rope, RopeExt},
};

use crate::{delta::same_snapshot, structure::tag_input::MarkupInput};

#[cfg(windows)]
#[path = "projected_input/windows_ime_end.rs"]
mod windows_ime_end;

pub(crate) trait ProjectedCoordinates: 'static {
    fn bounds(&self, editor: &EditorState, window: &Window) -> Option<Bounds<Pixels>>;
    fn index(&self, at: Point<Pixels>, editor: &EditorState, window: &Window) -> Option<usize>;
    fn rects(
        &self,
        range: Range<usize>,
        editor: &EditorState,
        window: &Window,
    ) -> Vec<Bounds<Pixels>>;
}

pub(crate) struct ProjectedInput {
    native: ElementInputHandler<EditorState>,
    editor: Entity<EditorState>,
    coordinates: Option<Box<dyn ProjectedCoordinates>>,
    markup_input: Option<MarkupInput>,
    composition: Option<CompositionState>,
}

/// Retained by the pane because a new input handler is painted each frame.
#[derive(Clone, Default)]
pub(crate) struct CompositionState(Rc<RefCell<Composition>>);

#[derive(Default)]
struct Composition {
    start: Option<CompositionStart>,
    #[cfg(windows)]
    end: Option<windows_ime_end::EndToken>,
}

struct CompositionStart {
    before: Rope,
    marked: Rope,
    replaced: Range<usize>,
    selected: Range<usize>,
    reversed: bool,
}

impl CompositionState {
    pub(crate) fn clear(&self) {
        *self.0.borrow_mut() = Composition::default();
    }

    fn is_active(&self) -> bool {
        let composition = self.0.borrow();
        #[cfg(windows)]
        if composition.end.is_some() {
            return true;
        }
        composition.start.is_some()
    }
}

impl ProjectedInput {
    pub(crate) fn new(
        editor: Entity<EditorState>,
        coordinates: impl ProjectedCoordinates,
        window: &Window,
        cx: &App,
    ) -> Self {
        let bounds = coordinates
            .bounds(editor.read(cx), window)
            .unwrap_or_default();
        Self {
            native: ElementInputHandler::new(bounds, editor.clone()),
            editor,
            coordinates: Some(Box::new(coordinates)),
            markup_input: None,
            composition: None,
        }
    }

    pub(crate) fn stock(editor: Entity<EditorState>, cx: &App) -> Self {
        let bounds = editor.read(cx).input_bounds();
        Self {
            native: ElementInputHandler::new(bounds, editor.clone()),
            editor,
            coordinates: None,
            markup_input: None,
            composition: None,
        }
    }

    pub(crate) fn with_markup_input(mut self, markup_input: Option<MarkupInput>) -> Self {
        self.markup_input = markup_input;
        self
    }

    pub(crate) fn with_composition_state(mut self, composition: CompositionState) -> Self {
        self.composition = Some(composition);
        self
    }

    fn clear_finished_composition(&mut self, window: &mut Window, cx: &mut App) {
        let Some(composition) = &self.composition else {
            return;
        };
        if composition.is_active() && self.native.marked_text_range(window, cx).is_none() {
            composition.clear();
        }
    }

    fn cancel_windows_composition(&mut self, window: &mut Window, cx: &mut App) -> bool {
        let Some(composition) = self.composition.as_ref().filter(|_| cfg!(windows)) else {
            return false;
        };
        if self.native.marked_text_range(window, cx).is_none() {
            // The platform can send an empty replacement after a mark ended.
            // It must never delete the selection in the newly focused pane.
            composition.clear();
            return true;
        }
        if !self.native.accepts_text_input(window, cx) {
            return true;
        }
        let saved = composition.0.borrow_mut().start.take();
        let Some(start) =
            saved.filter(|start| same_snapshot(&start.marked, self.editor.read(cx).text()))
        else {
            // A composition started at an empty caret has no text to restore.
            return false;
        };
        let original = start.before.slice(start.replaced).to_string();
        // Replace the mark within the original IME transaction. GPUI drops
        // the resulting no-op history entry once the composition ends.
        self.native
            .replace_text_in_range(None, &original, window, cx);
        self.editor.update(cx, |editor, cx| {
            editor.set_selected_range_with_direction(start.selected, start.reversed, cx);
        });
        composition.clear();
        true
    }

    #[cfg(windows)]
    fn cancel_ended_composition(&mut self, window: &mut Window, cx: &mut App) {
        let ended = self.composition.as_ref().is_some_and(|composition| {
            composition
                .0
                .borrow()
                .end
                .as_ref()
                .is_some_and(|end| end.get())
        });
        if !ended {
            return;
        }
        if !self.cancel_windows_composition(window, cx) {
            self.native.replace_text_in_range(None, "", window, cx);
            self.clear_finished_composition(window, cx);
        }
    }

    #[cfg(all(test, windows))]
    pub(crate) fn end_composition_for_test(&mut self, window: &mut Window, cx: &mut App) {
        let composition = self.composition.as_ref().expect("tracked composition");
        composition.0.borrow_mut().end = Some(Rc::new(std::cell::Cell::new(true)));
        self.cancel_ended_composition(window, cx);
    }

    fn prepare_composition(
        &mut self,
        range: Option<&Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(composition) = self.composition.as_ref().filter(|_| cfg!(windows)) else {
            return;
        };
        let marked = self.native.marked_text_range(window, cx);
        let editor = self.editor.read(cx);
        let current = editor.text();
        let mut composition = composition.0.borrow_mut();
        let saved = &mut composition.start;
        if let Some(marked) = marked {
            if range.is_some_and(|range| range != &marked)
                || saved
                    .as_ref()
                    .is_some_and(|start| !same_snapshot(&start.marked, current))
            {
                *saved = None;
            }
            return;
        }
        let selected = editor.selected_range();
        let replaced = range.map_or_else(
            || selected.clone(),
            |range| {
                current.offset_utf16_to_offset(range.start)
                    ..current.offset_utf16_to_offset(range.end)
            },
        );
        *saved = (!replaced.is_empty() && current.try_slice(replaced.clone()).is_ok()).then(|| {
            CompositionStart {
                before: current.clone(),
                marked: current.clone(),
                replaced,
                selected,
                reversed: editor.is_selection_reversed(),
            }
        });
    }
}

impl InputHandler for ProjectedInput {
    fn selected_text_range(
        &mut self,
        ignore_disabled: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<UTF16Selection> {
        self.native.selected_text_range(ignore_disabled, window, cx)
    }

    fn marked_text_range(&mut self, window: &mut Window, cx: &mut App) -> Option<Range<usize>> {
        self.native.marked_text_range(window, cx)
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<String> {
        self.native.text_for_range(range, adjusted, window, cx)
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        #[cfg(windows)]
        self.cancel_ended_composition(window, cx);
        if range.is_none() && text.is_empty() && self.cancel_windows_composition(window, cx) {
            return;
        }
        let completed_markup = range.is_none()
            && self
                .markup_input
                .as_ref()
                .is_some_and(|input| input.complete(&self.editor, text, window, cx));
        if !completed_markup {
            self.native.replace_text_in_range(range, text, window, cx);
        }
        self.clear_finished_composition(window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        #[cfg(windows)]
        self.cancel_ended_composition(window, cx);
        if range.is_none() && text.is_empty() && self.cancel_windows_composition(window, cx) {
            return;
        }
        self.prepare_composition(range.as_ref(), window, cx);
        self.native
            .replace_and_mark_text_in_range(range, text, selection, window, cx);
        #[cfg(windows)]
        if let Some(composition) = self.composition.as_ref() {
            if self.native.marked_text_range(window, cx).is_none() {
                composition.clear();
            } else {
                if let Some(start) = composition.0.borrow_mut().start.as_mut() {
                    start.marked = self.editor.read(cx).text().clone();
                }
                windows_ime_end::watch(&self.editor, composition, window, cx);
            }
        }
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut App) {
        #[cfg(windows)]
        self.cancel_ended_composition(window, cx);
        self.native.unmark_text(window, cx);
        if let Some(composition) = &self.composition {
            composition.clear();
        }
    }

    fn paste(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut App) {
        #[cfg(windows)]
        self.cancel_ended_composition(window, cx);
        if let Some(text) = item.text() {
            if self
                .markup_input
                .as_ref()
                .is_some_and(|input| input.paste_link(&self.editor, &text, window, cx))
            {
                return;
            }
            // Use the stock editor's line-ending normalization.
            if text.contains('\r') {
                if self.native.accepts_text_input(window, cx)
                    && self.native.marked_text_range(window, cx).is_none()
                {
                    self.native.replace_text_in_range(
                        None,
                        &text.replace("\r\n", "\n").replace('\r', "\n"),
                        window,
                        cx,
                    );
                    self.clear_finished_composition(window, cx);
                }
                return;
            }
        }
        self.native.paste(item, window, cx);
        self.clear_finished_composition(window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Bounds<Pixels>> {
        match &self.coordinates {
            Some(coords) => coords
                .rects(range, self.editor.read(cx), window)
                .into_iter()
                .next(),
            None => self.native.bounds_for_range(range, window, cx),
        }
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<usize> {
        match &self.coordinates {
            Some(coords) => coords.index(point, self.editor.read(cx), window),
            None => self.native.character_index_for_point(point, window, cx),
        }
    }

    fn selection_bounds_for_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<Bounds<Pixels>> {
        match &self.coordinates {
            Some(coords) => coords.rects(range, self.editor.read(cx), window),
            None => self.native.selection_bounds_for_range(range, window, cx),
        }
    }

    fn set_selected_text_range(&mut self, range: Range<usize>, window: &mut Window, cx: &mut App) {
        self.native.set_selected_text_range(range, window, cx);
    }

    fn element_bounds(&mut self, window: &mut Window, cx: &mut App) -> Option<Bounds<Pixels>> {
        match &self.coordinates {
            Some(coords) => coords.bounds(self.editor.read(cx), window),
            None => self.native.element_bounds(window, cx),
        }
    }

    fn text_length_utf16(&mut self, window: &mut Window, cx: &mut App) -> Option<usize> {
        self.native.text_length_utf16(window, cx)
    }

    fn accepts_text_input(&mut self, window: &mut Window, cx: &mut App) -> bool {
        self.native.accepts_text_input(window, cx)
    }

    fn text_input_editable_range(
        &mut self,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Range<usize>> {
        self.native.text_input_editable_range(window, cx)
    }

    fn prefers_ime_for_printable_keys(&mut self, window: &mut Window, cx: &mut App) -> bool {
        self.native.prefers_ime_for_printable_keys(window, cx)
    }

    fn text_input_configuration(
        &mut self,
        window: &mut Window,
        cx: &mut App,
    ) -> TextInputConfiguration {
        self.native.text_input_configuration(window, cx)
    }
}
