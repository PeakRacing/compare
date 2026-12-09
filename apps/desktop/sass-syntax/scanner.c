/* Indented Sass layout. Keep line terminators out of declarations and include
 * the newline before a nested body in that block's selectable source range. */
#include "tree_sitter/alloc.h"
#include "tree_sitter/parser.h"
#include <string.h>

enum Token { INDENT, DEDENT, NEWLINE, ERROR_SENTINEL, LINE_BREAK, COMMENT, LINE_COMMENT };

enum { MAX_DEPTH = (TREE_SITTER_SERIALIZATION_BUFFER_SIZE - 4) / sizeof(uint32_t) };
typedef struct {
  uint32_t widths[MAX_DEPTH];
  uint8_t depth, dedents;
  bool ended;
} Layout;

void *tree_sitter_sass_external_scanner_create(void) { return ts_calloc(1, sizeof(Layout)); }
void tree_sitter_sass_external_scanner_destroy(void *p) { ts_free(p); }

unsigned tree_sitter_sass_external_scanner_serialize(void *p, char *out) {
  Layout *s = p;
  out[0] = (char)s->depth;
  out[1] = (char)s->dedents;
  out[2] = (char)s->ended;
  unsigned bytes = sizeof(uint32_t) * s->depth;
  memcpy(out + 3, s->widths, bytes);
  return 3 + bytes;
}

void tree_sitter_sass_external_scanner_deserialize(void *p, const char *in, unsigned len) {
  Layout *s = p;
  s->depth = s->dedents = 0;
  s->ended = false;
  if (len < 3) return;
  uint8_t depth = (uint8_t)in[0];
  if (depth > MAX_DEPTH || len != 3 + sizeof(uint32_t) * depth ||
      (uint8_t)in[1] > depth) return;
  s->depth = depth;
  s->dedents = (uint8_t)in[1];
  s->ended = in[2] != 0;
  memcpy(s->widths, in + 3, sizeof(uint32_t) * depth);
}

static bool eol(int32_t c) { return c == '\n' || c == '\r'; }

static bool comment(TSLexer *lexer, const bool *valid, bool whole_line) {
  uint32_t indent = lexer->get_column(lexer);
  lexer->advance(lexer, false);
  bool block = lexer->lookahead == '*';
  if (!(block ? valid[COMMENT] : lexer->lookahead == '/' && valid[LINE_COMMENT])) return false;
  lexer->advance(lexer, false);
  lexer->result_symbol = block ? COMMENT : LINE_COMMENT;
  while (!lexer->eof(lexer)) {
    if (eol(lexer->lookahead) && (whole_line || !block)) {
      lexer->mark_end(lexer);
      if (!whole_line) return true;
      if (lexer->lookahead == '\r') lexer->advance(lexer, false);
      if (lexer->lookahead == '\n') lexer->advance(lexer, false);
      uint32_t spaces = 0;
      while (lexer->lookahead == ' ' || lexer->lookahead == '\t') {
        ++spaces;
        lexer->advance(lexer, false);
      }
      if (spaces < indent + 2) return true;
    } else if (block && lexer->lookahead == '*') {
      lexer->advance(lexer, false);
      if (lexer->lookahead == '/') {
        lexer->advance(lexer, false);
        break;
      }
    } else {
      lexer->advance(lexer, false);
    }
  }
  lexer->mark_end(lexer);
  return true;
}

bool tree_sitter_sass_external_scanner_scan(void *p, TSLexer *lexer, const bool *valid) {
  Layout *s = p;
  if (valid[ERROR_SENTINEL]) return false;
  if (s->dedents && valid[DEDENT]) {
    --s->dedents;
    --s->depth;
    lexer->result_symbol = DEDENT;
    return true;
  }
  lexer->mark_end(lexer);
  bool whole_line = lexer->get_column(lexer) == 0;
  while (lexer->lookahead == ' ' || lexer->lookahead == '\t') lexer->advance(lexer, whole_line);
  if (lexer->lookahead == '/') return comment(lexer, valid, whole_line);
  if (!eol(lexer->lookahead) && !lexer->eof(lexer)) return false;
  if (!s->ended && valid[NEWLINE]) {
    s->ended = true;
    lexer->result_symbol = NEWLINE;
    return true;
  }

  bool crossed = false;
  uint32_t width = 0;
  while (eol(lexer->lookahead)) {
    lexer->advance(lexer, false);
    if (!crossed) lexer->mark_end(lexer);
    crossed = true;
    width = 0;
    while (lexer->lookahead == ' ' || lexer->lookahead == '\t') {
      ++width;
      lexer->advance(lexer, false);
    }
  }
  bool eof = lexer->eof(lexer);
  if (eof) width = 0;
  uint32_t current = s->depth ? s->widths[s->depth - 1] : 0;
  if (width > current && valid[INDENT]) lexer->mark_end(lexer);
  if (lexer->lookahead == '/') {
    lexer->advance(lexer, false);
    if (lexer->lookahead == '/' || lexer->lookahead == '*') width = current;
  }
  if (width < current && valid[DEDENT]) {
    --s->depth;
    uint8_t remaining = s->depth;
    while (remaining && width < s->widths[remaining - 1]) --remaining;
    s->dedents = s->depth - remaining;
    s->ended = eof;
    lexer->result_symbol = DEDENT;
    return true;
  }
  if (width > current && valid[INDENT] && s->depth < MAX_DEPTH) {
    s->widths[s->depth++] = width;
    s->ended = false;
    lexer->result_symbol = INDENT;
    return true;
  }
  if (crossed && valid[LINE_BREAK]) {
    s->ended = eof;
    lexer->result_symbol = LINE_BREAK;
    return true;
  }
  return false;
}
