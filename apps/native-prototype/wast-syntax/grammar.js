// WebAssembly text navigation, based on @codemirror/lang-wast 6.0.2 (MIT).
// Generate with tree-sitter 0.26.3 and --abi 14, then copy generated/parser.c here.
const idChars = /[0-9A-Za-z!#$%&'*+./:<=>?@^_`|~-]/;
const digits = /[0-9](_?[0-9])*/;
const hex = /[0-9a-fA-F](_?[0-9a-fA-F])*/;

module.exports = grammar({
  name: "ccmp_wast",
  extras: $ => [/[ \n\r\t]/, $.line_comment, $.block_comment],
  rules: {
    module: $ => seq(repeat($._expression), optional(alias($._open_application, $.application))),
    _expression: $ => choice($.application, $.word, $.identifier, $.number, $.string),
    application: $ => seq("(", repeat($._expression), ")"),
    // Preserve nested groups at EOF while the author is still typing.
    _open_application: $ => seq("(", repeat($._expression), optional(alias($._open_application, $.application))),
    word: _ => token(seq(/[a-z]/, repeat(idChars))),
    identifier: _ => token(seq("$", repeat1(idChars))),
    number: _ => token(seq(optional(/[+-]/), choice(
      seq(digits, optional(seq(".", optional(digits))), optional(seq(/[eE]/, optional(/[+-]/), digits))),
      seq("0x", hex, optional(seq(".", optional(hex))), optional(seq(/[pP]/, optional(/[+-]/), hex)))
    ))),
    string: _ => /"([^"\\]|\\[\s\S])*"/,
    line_comment: _ => /;;[^\n]*/,
    block_comment: _ => /\(;([^;]|;+[^;)])*;+\)/,
  },
});
