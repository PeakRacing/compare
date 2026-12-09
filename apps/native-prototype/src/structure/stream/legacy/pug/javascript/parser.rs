//! Continuations for JavaScript expressions embedded in Pug.

use super::{Cursor, Kind, Lexeme, Mode, Tag, arrow_argument, js_space, word};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lexical {
    Normal,
    Var,
    Else,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Element {
    Expression,
    Argument,
    Object,
    ItemPattern,
    PropertyPattern,
    Export,
    Import,
}

impl Element {
    fn rule(self) -> Rule {
        match self {
            Self::Expression => Rule::Expression(false),
            Self::Argument => Rule::Argument,
            Self::Object => Rule::ObjectProperty,
            Self::ItemPattern => Rule::ItemPattern,
            Self::PropertyPattern => Rule::PropertyPattern,
            Self::Export => Rule::ExportField,
            Self::Import => Rule::ImportSpec,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Rule {
    Statement,
    Block,
    Expression(bool),
    MaybeExpression,
    ParenExpression,
    ExpressionOperator(bool),
    Quasi,
    ContinueQuasi,
    ArrowBody(bool),
    MaybeTarget(bool),
    Target(bool),
    MaybeLabel,
    Property,
    ObjectProperty,
    GetterSetter,
    AfterProperty,
    List(Element, char),
    ListTail(Element, char),
    OptionalItem(Element, char),
    ArrayLiteral,
    Expect(Tag),
    VarDef,
    Pattern,
    PropertyPattern,
    ItemPattern,
    MaybeAssign,
    VarList,
    MaybeElse,
    CatchBinding,
    ForStart,
    ForBinding,
    ForTail,
    Function,
    Argument,
    ClassName,
    ClassExpression,
    ClassNameAfter,
    ClassBody,
    ClassField,
    TypeExpression,
    AfterExport,
    ExportField,
    AfterImport,
    ImportSpec,
    MoreImports,
    MaybeAs,
    MaybeFrom,
    PushLexical(Lexical),
    PopLexical,
    PushScope(bool),
    PopScope,
}

impl Rule {
    fn action(self) -> bool {
        matches!(
            self,
            Self::PushLexical(_) | Self::PopLexical | Self::PushScope(_) | Self::PopScope
        )
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Scope {
    variables: Vec<Arc<str>>,
    block: bool,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    rules: Vec<Rule>,
    lexical: Vec<Lexical>,
    scopes: Vec<Scope>,
    local: Vec<Arc<str>>,
}

pub(super) struct Input<'a, 'b> {
    pub(super) cursor: &'b mut Cursor<'a>,
    pub(super) start: usize,
    pub(super) token: Lexeme<'a>,
    pub(super) style: &'b mut Option<Kind>,
    pub(super) arrow_at: &'b mut Option<usize>,
    pub(super) mode: &'b mut Mode,
    pub(super) previous: &'b mut Tag,
}

impl Input<'_, '_> {
    fn mark(&mut self, kind: Kind) {
        *self.style = Some(kind);
    }

    fn followed_by(&self, ch: char) -> bool {
        self.cursor
            .rest()
            .trim_start_matches(js_space)
            .starts_with(ch)
    }
}

impl State {
    pub(super) fn checkpointable(&self) -> bool {
        self.rules.len() <= 96
            && self.lexical.len() <= 64
            && self.scopes.len() <= 32
            && self.local.len() <= 64
            && self.scopes.iter().all(|scope| scope.variables.len() <= 64)
    }

    pub(super) fn token(&mut self, input: &mut Input<'_, '_>) {
        loop {
            let rule = self.rules.pop().unwrap_or(Rule::Statement);
            if self.step(rule, input) {
                break;
            }
        }
        while self.rules.last().is_some_and(|rule| rule.action()) {
            let rule = self.rules.pop().unwrap();
            self.apply(rule);
        }
        if *input.style != Some(Kind::Definition)
            && input.token.tag == Tag::Word
            && self.in_scope(input.token.text)
            && input.style.is_none_or(|style| style == Kind::Word)
        {
            input.mark(Kind::Local);
        }
    }

    fn push(&mut self, rules: &[Rule]) {
        self.rules.extend(rules.iter().rev().copied());
    }

    fn accept(&mut self, next: &[Rule]) -> bool {
        self.push(next);
        true
    }

    fn retry(&mut self, next: &[Rule]) -> bool {
        self.push(next);
        false
    }

    fn group(&mut self, item: Element, close: char) -> bool {
        self.accept(&[
            Rule::PushLexical(Lexical::Normal),
            Rule::List(item, close),
            Rule::PopLexical,
        ])
    }

    fn apply(&mut self, rule: Rule) {
        match rule {
            Rule::PushLexical(kind) => self.lexical.push(kind),
            Rule::PopLexical => {
                self.lexical.pop();
            }
            Rule::PushScope(block) => {
                self.scopes.push(Scope {
                    variables: std::mem::take(&mut self.local),
                    block,
                });
                if !block {
                    self.local.push(Arc::from("arguments"));
                    self.local.push(Arc::from("this"));
                }
            }
            Rule::PopScope => {
                if let Some(scope) = self.scopes.pop() {
                    self.local = scope.variables;
                }
            }
            _ => unreachable!("only lexical and scope continuations are applied immediately"),
        }
    }

    fn in_scope(&self, name: &str) -> bool {
        self.local.iter().any(|var| **var == *name)
            || self
                .scopes
                .iter()
                .rev()
                .any(|scope| scope.variables.iter().any(|var| **var == *name))
    }

    fn register(&mut self, input: &mut Input<'_, '_>) {
        input.mark(Kind::Definition);
        if let Some(context) = self.scopes.last() {
            let list = if context.block && self.lexical.last() == Some(&Lexical::Var) {
                let Some(scope) = self.scopes.iter_mut().rev().find(|scope| !scope.block) else {
                    return;
                };
                &mut scope.variables
            } else {
                &mut self.local
            };
            let name = input.token.text;
            if !list.iter().any(|var| **var == *name) {
                list.push(Arc::from(name));
            }
        }
    }

    fn step(&mut self, rule: Rule, input: &mut Input<'_, '_>) -> bool {
        use Rule::*;
        use Tag::Character as C;
        const NORMAL: Rule = PushLexical(Lexical::Normal);
        const EXPR: Rule = Expression(true);
        let Lexeme { tag, text } = input.token;
        match rule {
            Statement => self.statement(input),
            Expression(comma) => self.expression(input, comma),
            ExpressionOperator(comma) => self.expression_operator(input, comma),
            MaybeExpression if is_expression_end(tag) => false,
            MaybeExpression => self.retry(&[EXPR]),
            ParenExpression if tag == C('(') => {
                self.accept(&[NORMAL, MaybeExpression, Expect(C(')')), PopLexical])
            }
            ParenExpression => false,
            Block if tag == C('}') => true,
            Block => self.retry(&[Statement, Block]),
            Expect(wanted) if tag == wanted => true,
            Expect(wanted) if wanted == C(';') || matches!(tag, C('}' | ')' | ']')) => false,
            Expect(wanted) => self.accept(&[Expect(wanted)]),
            Quasi if tag == Tag::Quasi && text.ends_with(concat!("$", "{")) => {
                self.accept(&[MaybeExpression, ContinueQuasi])
            }
            Quasi if tag == Tag::Quasi => self.accept(&[Quasi]),
            Quasi => false,
            ContinueQuasi if tag == C('}') => {
                input.mark(Kind::Value);
                *input.mode = Mode::Quasi;
                self.accept(&[Quasi])
            }
            ContinueQuasi => false,
            ArrowBody(comma) => {
                *input.arrow_at = arrow_argument(input.cursor.line, input.start);
                self.retry(&[if tag == C('{') {
                    Statement
                } else {
                    Expression(comma)
                }])
            }
            MaybeTarget(comma) if tag == C('.') => self.accept(&[Target(comma)]),
            MaybeTarget(comma) => self.retry(&[Expression(comma)]),
            Target(comma) if text == "target" => {
                input.mark(Kind::Global);
                self.accept(&[ExpressionOperator(comma)])
            }
            Target(_) => false,
            MaybeLabel if tag == C(':') => self.accept(&[PopLexical, Statement]),
            MaybeLabel => self.retry(&[ExpressionOperator(true), Expect(C(';')), PopLexical]),
            Property if tag == Tag::Word => {
                input.mark(Kind::Member);
                true
            }
            Property => false,
            ObjectProperty => self.object_property(input),
            GetterSetter if tag == Tag::Word => {
                input.mark(Kind::Member);
                self.accept(&[Function])
            }
            GetterSetter => self.retry(&[AfterProperty]),
            AfterProperty if tag == C(':') => self.accept(&[Expression(false)]),
            AfterProperty if tag == C('(') => self.retry(&[Function]),
            AfterProperty => false,
            List(_, close) if tag == C(close) => true,
            List(item, close) => self.retry(&[item.rule(), ListTail(item, close)]),
            ListTail(item, close) if tag == C(',') => {
                self.accept(&[OptionalItem(item, close), ListTail(item, close)])
            }
            ListTail(_, close) if tag == C(close) => true,
            ListTail(_, close) => self.accept(&[Expect(C(close))]),
            OptionalItem(_, close) if tag == C(close) => false,
            OptionalItem(item, _) => self.retry(&[item.rule()]),
            ArrayLiteral if tag == C(']') => true,
            ArrayLiteral => self.retry(&[List(Element::Expression, ']')]),
            VarDef if text == "enum" => {
                input.mark(Kind::Global);
                self.accept(&[
                    NORMAL,
                    Pattern,
                    Expect(C('{')),
                    NORMAL,
                    List(Element::ItemPattern, '}'),
                    PopLexical,
                    PopLexical,
                ])
            }
            VarDef => self.retry(&[Pattern, MaybeAssign, VarList]),
            Pattern => match tag {
                Tag::Word => {
                    self.register(input);
                    true
                }
                Tag::Spread => self.accept(&[Pattern]),
                C('[') => self.group(Element::ItemPattern, ']'),
                C('{') => self.group(Element::PropertyPattern, '}'),
                _ => false,
            },
            ItemPattern => self.retry(&[Pattern, MaybeAssign]),
            PropertyPattern if tag == Tag::Word && !input.followed_by(':') => {
                self.register(input);
                self.accept(&[MaybeAssign])
            }
            PropertyPattern if tag == Tag::Spread => self.accept(&[Pattern]),
            PropertyPattern if tag == C('}') => false,
            PropertyPattern if tag == C('[') => {
                self.accept(&[EXPR, Expect(C(']')), Expect(C(':')), PropertyPattern])
            }
            PropertyPattern => {
                if tag == Tag::Word {
                    input.mark(Kind::Member);
                }
                self.accept(&[Expect(C(':')), Pattern, MaybeAssign])
            }
            MaybeAssign if text == "=" => self.accept(&[Expression(false)]),
            MaybeAssign => false,
            VarList if tag == C(',') => self.accept(&[VarDef]),
            VarList => false,
            MaybeElse if tag == Tag::KeywordB && text == "else" => {
                self.accept(&[PushLexical(Lexical::Else), Statement, PopLexical])
            }
            MaybeElse => false,
            CatchBinding if tag == C('(') => self.accept(&[Argument, Expect(C(')'))]),
            CatchBinding => false,
            ForStart if text == "await" => self.accept(&[ForStart]),
            ForStart if tag == C('(') => self.accept(&[NORMAL, ForBinding, PopLexical]),
            ForStart => false,
            ForBinding if tag == Tag::Var => self.accept(&[VarDef, ForTail]),
            ForBinding if tag == Tag::Word => self.accept(&[ForTail]),
            ForBinding => self.retry(&[ForTail]),
            ForTail if tag == C(')') => true,
            ForTail if tag == C(';') => self.accept(&[ForTail]),
            ForTail if matches!(text, "in" | "of") => {
                input.mark(Kind::Global);
                self.accept(&[EXPR, ForTail])
            }
            ForTail => self.retry(&[EXPR, ForTail]),
            Function if text == "*" => {
                input.mark(Kind::Global);
                self.accept(&[Function])
            }
            Function if tag == Tag::Word => {
                self.register(input);
                self.accept(&[Function])
            }
            Function if tag == C('(') => self.accept(&[
                PushScope(false),
                NORMAL,
                List(Element::Argument, ')'),
                PopLexical,
                Statement,
                PopScope,
            ]),
            Function => false,
            Argument if tag == Tag::Spread => self.accept(&[Argument]),
            Argument => {
                if text == "@" {
                    self.push(&[EXPR, Argument]);
                }
                self.retry(&[Pattern, MaybeAssign])
            }
            ClassExpression if tag == Tag::Word => self.retry(&[ClassName]),
            ClassExpression => self.retry(&[ClassNameAfter]),
            ClassName if tag == Tag::Word => {
                self.register(input);
                self.accept(&[ClassNameAfter])
            }
            ClassName => false,
            ClassNameAfter if text == "extends" || text == "implements" => {
                if text == "implements" {
                    input.mark(Kind::Global);
                }
                self.accept(&[EXPR, ClassNameAfter])
            }
            ClassNameAfter if tag == C('{') => self.accept(&[NORMAL, ClassBody, PopLexical]),
            ClassNameAfter => false,
            ClassBody => self.class_body(input),
            ClassField if matches!(text, "!" | "?") => self.accept(&[ClassField]),
            ClassField if text == "=" => self.accept(&[Expression(false)]),
            ClassField if tag == C(':') => self.accept(&[TypeExpression, MaybeAssign]),
            ClassField => self.retry(&[Function]),
            TypeExpression if tag == Tag::Word || text == "void" => {
                input.mark(Kind::Type);
                true
            }
            TypeExpression => false,
            AfterExport if text == "*" => {
                input.mark(Kind::Global);
                self.accept(&[MaybeFrom, Expect(C(';'))])
            }
            AfterExport if text == "default" => {
                input.mark(Kind::Global);
                self.accept(&[EXPR, Expect(C(';'))])
            }
            AfterExport if tag == C('{') => {
                self.accept(&[List(Element::Export, '}'), MaybeFrom, Expect(C(';'))])
            }
            AfterExport => self.retry(&[Statement]),
            ExportField if text == "as" => {
                input.mark(Kind::Global);
                self.accept(&[Expect(Tag::Word)])
            }
            ExportField if tag == Tag::Word => self.retry(&[Expression(false), ExportField]),
            ExportField => false,
            AfterImport if tag == Tag::String => true,
            AfterImport if tag == C('(') => self.retry(&[EXPR]),
            AfterImport if tag == C('.') => self.retry(&[ExpressionOperator(true)]),
            AfterImport => self.retry(&[ImportSpec, MoreImports, MaybeFrom]),
            ImportSpec if tag == C('{') => self.group(Element::Import, '}'),
            ImportSpec => {
                if tag == Tag::Word {
                    self.register(input);
                }
                if text == "*" {
                    input.mark(Kind::Global);
                }
                self.accept(&[MaybeAs])
            }
            MoreImports if tag == C(',') => self.accept(&[ImportSpec, MoreImports]),
            MoreImports => false,
            MaybeAs if text == "as" => {
                input.mark(Kind::Global);
                self.accept(&[ImportSpec])
            }
            MaybeAs => false,
            MaybeFrom if text == "from" => {
                input.mark(Kind::Global);
                self.accept(&[EXPR])
            }
            MaybeFrom => false,
            action => {
                self.apply(action);
                false
            }
        }
    }

    fn statement(&mut self, input: &mut Input<'_, '_>) -> bool {
        use Rule::*;
        use Tag::Character as C;
        const NORMAL: Rule = PushLexical(Lexical::Normal);
        match input.token.tag {
            Tag::Var => {
                let lexical = if input.token.text == "var" {
                    Lexical::Var
                } else {
                    Lexical::Normal
                };
                self.accept(&[PushLexical(lexical), VarDef, Expect(C(';')), PopLexical])
            }
            Tag::KeywordA => self.accept(&[NORMAL, ParenExpression, Statement, PopLexical]),
            Tag::KeywordB => self.accept(&[NORMAL, Statement, PopLexical]),
            Tag::KeywordD => {
                if input.cursor.rest().chars().all(js_space) {
                    true
                } else {
                    self.accept(&[NORMAL, MaybeExpression, Expect(C(';')), PopLexical])
                }
            }
            Tag::Debugger => self.accept(&[Expect(C(';'))]),
            C('{') => self.accept(&[NORMAL, PushScope(true), Block, PopLexical, PopScope]),
            C(';') => true,
            Tag::If => {
                if self.lexical.last() == Some(&Lexical::Else)
                    && self.rules.last() == Some(&PopLexical)
                {
                    self.rules.pop();
                    self.apply(PopLexical);
                }
                self.accept(&[NORMAL, ParenExpression, Statement, PopLexical, MaybeElse])
            }
            Tag::Function => self.accept(&[Function]),
            Tag::For => self.accept(&[
                NORMAL,
                PushScope(true),
                ForStart,
                Statement,
                PopScope,
                PopLexical,
            ]),
            Tag::Class => self.accept(&[NORMAL, ClassName, PopLexical]),
            Tag::Word => self.accept(&[NORMAL, MaybeLabel]),
            Tag::Switch => self.accept(&[
                NORMAL,
                ParenExpression,
                Expect(C('{')),
                NORMAL,
                PushScope(true),
                Block,
                PopLexical,
                PopLexical,
                PopScope,
            ]),
            Tag::Case => self.accept(&[Expression(true), Expect(C(':'))]),
            Tag::Default => self.accept(&[Expect(C(':'))]),
            Tag::Catch => self.accept(&[
                NORMAL,
                PushScope(false),
                CatchBinding,
                Statement,
                PopLexical,
                PopScope,
            ]),
            Tag::Export => self.accept(&[NORMAL, AfterExport, PopLexical]),
            Tag::Import => self.accept(&[NORMAL, AfterImport, PopLexical]),
            Tag::Async => self.accept(&[Statement]),
            _ if input.token.text == "@" => self.accept(&[Expression(true), Statement]),
            _ => self.retry(&[NORMAL, Expression(true), Expect(C(';')), PopLexical]),
        }
    }

    fn expression(&mut self, input: &mut Input<'_, '_>, comma: bool) -> bool {
        use Rule::*;
        use Tag::Character as C;
        const NORMAL: Rule = PushLexical(Lexical::Normal);
        let tag = input.token.tag;
        if *input.arrow_at == Some(input.start) {
            if tag == C('(') {
                return self.accept(&[
                    PushScope(false),
                    NORMAL,
                    List(Element::Argument, ')'),
                    PopLexical,
                    Expect(Tag::Arrow),
                    ArrowBody(comma),
                    PopScope,
                ]);
            }
            if tag == Tag::Word {
                return self.retry(&[
                    PushScope(false),
                    Pattern,
                    Expect(Tag::Arrow),
                    ArrowBody(comma),
                    PopScope,
                ]);
            }
        }
        let operator = ExpressionOperator(comma);
        match tag {
            Tag::Atom
            | Tag::Word
            | Tag::Number
            | Tag::String
            | Tag::Regex
            | Tag::This
            | Tag::Import => self.accept(&[operator]),
            Tag::Function => self.accept(&[Function, operator]),
            Tag::Class => self.accept(&[NORMAL, ClassExpression, PopLexical]),
            Tag::KeywordC | Tag::Async | Tag::Operator | Tag::Spread => {
                self.accept(&[Expression(comma)])
            }
            C('(') => self.accept(&[
                NORMAL,
                MaybeExpression,
                Expect(C(')')),
                PopLexical,
                operator,
            ]),
            C('[') => self.accept(&[NORMAL, ArrayLiteral, PopLexical, operator]),
            C('{') => {
                self.push(&[operator]);
                self.group(Element::Object, '}')
            }
            Tag::Quasi => self.retry(&[Quasi, operator]),
            Tag::New => self.accept(&[MaybeTarget(comma)]),
            _ => true,
        }
    }

    fn expression_operator(&mut self, input: &mut Input<'_, '_>, comma: bool) -> bool {
        use Rule::*;
        use Tag::Character as C;
        let Lexeme { tag, text } = input.token;
        let same = ExpressionOperator(comma);
        let expr = Expression(comma);
        match tag {
            C(',') if comma => self.accept(&[MaybeExpression]),
            Tag::Arrow => self.accept(&[PushScope(false), ArrowBody(comma), PopScope]),
            Tag::Operator if text.contains("++") || text.contains("--") => self.accept(&[same]),
            Tag::Operator if text == "?" => self.accept(&[Expression(true), Expect(C(':')), expr]),
            Tag::Operator => self.accept(&[expr]),
            Tag::Quasi => self.retry(&[Quasi, same]),
            C('(') => {
                self.push(&[same]);
                self.group(Element::Expression, ')')
            }
            C('.') => self.accept(&[Property, same]),
            C('[') => self.accept(&[
                PushLexical(Lexical::Normal),
                MaybeExpression,
                Expect(C(']')),
                PopLexical,
                same,
            ]),
            Tag::Regex => {
                // A regexp guessed by the lexer can be division in expression context.
                input.cursor.pos = input.start + 1;
                *input.previous = Tag::Operator;
                input.mark(Kind::Operator);
                self.accept(&[expr])
            }
            _ => false,
        }
    }

    fn object_property(&mut self, input: &mut Input<'_, '_>) -> bool {
        use Rule::*;
        use Tag::Character as C;
        let Lexeme { tag, text } = input.token;
        if tag == Tag::Async {
            input.mark(Kind::Member);
            return self.accept(&[ObjectProperty]);
        }
        if tag == Tag::Word || *input.style == Some(Kind::Global) {
            input.mark(Kind::Member);
            return self.accept(&[if matches!(text, "get" | "set") {
                GetterSetter
            } else {
                AfterProperty
            }]);
        }
        match tag {
            Tag::Number | Tag::String => {
                input.mark(if tag == Tag::Number {
                    Kind::NumberProperty
                } else {
                    Kind::StringProperty
                });
                self.accept(&[AfterProperty])
            }
            C('[') => self.accept(&[Expression(true), Expect(C(']')), AfterProperty]),
            Tag::Spread => self.accept(&[Expression(false), AfterProperty]),
            _ if text == "*" => {
                input.mark(Kind::Global);
                self.accept(&[ObjectProperty])
            }
            C(':') => self.retry(&[AfterProperty]),
            _ => false,
        }
    }

    fn class_body(&mut self, input: &mut Input<'_, '_>) -> bool {
        use Rule::*;
        use Tag::Character as C;
        let Lexeme { tag, text } = input.token;
        if tag == Tag::Async
            || (tag == Tag::Word
                && matches!(text, "static" | "get" | "set")
                && input.cursor.rest().starts_with(js_space)
                && {
                    let tail = input.cursor.rest().trim_start_matches(js_space);
                    tail.strip_prefix('#').unwrap_or(tail).starts_with(word)
                })
        {
            input.mark(Kind::Global);
            return self.accept(&[ClassBody]);
        }
        if tag == Tag::Word || *input.style == Some(Kind::Global) {
            input.mark(Kind::Member);
            return self.accept(&[ClassField, ClassBody]);
        }
        match tag {
            Tag::Number | Tag::String => self.accept(&[ClassField, ClassBody]),
            C('[') => self.accept(&[Expression(true), Expect(C(']')), ClassField, ClassBody]),
            _ if text == "*" => {
                input.mark(Kind::Global);
                self.accept(&[ClassBody])
            }
            C(';' | ',') => self.accept(&[ClassBody]),
            C('}') => true,
            _ if text == "@" => self.accept(&[Expression(true), ClassBody]),
            _ => false,
        }
    }
}

fn is_expression_end(tag: Tag) -> bool {
    matches!(tag, Tag::Character(';' | '}' | ')' | ']' | ','))
}
