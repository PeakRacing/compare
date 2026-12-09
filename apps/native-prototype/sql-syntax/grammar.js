// Navigation structure used by the SQL language mode in the comparison editor.
// Regenerate with tree-sitter 0.26.3: tree-sitter generate --abi 14 -o generated grammar.js
// Copy generated/parser.c and generated/tree_sitter/parser.h alongside this grammar.
module.exports = grammar({
  name: "ccmp_sql",
  externals: $ => [$.block_comment, $.line_comment, $.string, $.quoted_identifier, $.operator],
  extras: $ => [/[ \t\r\n]+/, $.block_comment, $.line_comment],
  rules: {
    script: $ => repeat($.statement),
    statement: $ => choice(";", prec.right(seq(repeat1($._item), optional(";")))),
    _item: $ => choice(
      $.identifier, $.quoted_identifier, $.qualified_name, $.string, $.number,
      $.variable, $.operator, ",", ":", $.parens, $.braces, $.brackets
    ),
    qualified_name: $ => prec.right(seq(
      $._name, ".", optional(seq($._name, repeat(seq(".", $._name)), optional(".")))
    )),
    _name: $ => choice($.identifier, $.quoted_identifier),
    parens: $ => seq("(", repeat($._item), ")"),
    braces: $ => seq("{", repeat($._item), "}"),
    brackets: $ => seq("[", repeat($._item), "]"),
    identifier: _ => /[a-zA-Z][a-zA-Z_0-9]*/,
    number: _ => token(choice(
      /([0-9]+(\.[0-9]*)?|\.[0-9]+)([eE][+-]?[0-9]*)?/,
      /0[xX][a-fA-F0-9]*/, /[xX]'[a-fA-F0-9]*'?/,
      /[bB]'[01]*'?/, /[bB]"[01]*"?/
    )),
    variable: _ => /\?\??([A-Za-z0-9_]*|'[^']*'?|"[^"]*"?|`[^`]*`?)/,
  }
});
