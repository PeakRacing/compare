#include "tree_sitter/parser.h"
#include <string.h>

// Each generated language has the same navigation rules but its own lexer.
enum Token { BLOCK_COMMENT, LINE_COMMENT, STRING, QUOTED_IDENTIFIER, OPERATOR };

void *tree_sitter_ccmp_sql_external_scanner_create(void) { return NULL; }
void tree_sitter_ccmp_sql_external_scanner_destroy(void *payload) {}
unsigned tree_sitter_ccmp_sql_external_scanner_serialize(void *payload, char *buffer) { return 0; }
void tree_sitter_ccmp_sql_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {}

static void advance(TSLexer *lexer) { lexer->advance(lexer, false); }

static bool one_of(int32_t ch, const char *ascii) {
    return ch > 0 && ch < 128 && strchr(ascii, (int)ch) != NULL;
}

static bool quoted(TSLexer *lexer, int32_t quote, bool escapes) {
    while (!lexer->eof(lexer)) {
        int32_t ch = lexer->lookahead;
        advance(lexer);
        if (ch == quote) break;
        if (escapes && ch == '\\' && !lexer->eof(lexer)) advance(lexer);
    }
    return true;
}

bool tree_sitter_ccmp_sql_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid) {
    while (one_of(lexer->lookahead, " \t\r\n")) lexer->advance(lexer, true);
    if (lexer->eof(lexer)) return false;
    int32_t first = lexer->lookahead;
    advance(lexer);
    int32_t next = lexer->lookahead;
    if (first == '/' && next == '*' && valid[BLOCK_COMMENT]) {
        lexer->result_symbol = BLOCK_COMMENT;
        advance(lexer);
        unsigned depth = 1;
        while (depth && !lexer->eof(lexer)) {
            int32_t ch = lexer->lookahead;
            advance(lexer);
            if (ch == '*' && lexer->lookahead == '/') {
                advance(lexer);
                depth--;
            } else if (ch == '/' && lexer->lookahead == '*') {
                advance(lexer);
                depth++;
            }
        }
        return true;
    }
    if (((first == '-' && next == '-') || (SQL_CQL && first == '/' && next == '/')) && valid[LINE_COMMENT]) {
        lexer->result_symbol = LINE_COMMENT;
        while (!lexer->eof(lexer) && lexer->lookahead != '\n') advance(lexer);
        return true;
    }
    if (first == '"' && !SQL_PLS && valid[QUOTED_IDENTIFIER]) {
        lexer->result_symbol = QUOTED_IDENTIFIER;
        return quoted(lexer, first, false);
    }
    if (valid[STRING]) {
        lexer->result_symbol = STRING;
        if (first == '\'' || (SQL_PLS && first == '"')) return quoted(lexer, first, false);
        if ((one_of(first, "Ee") || (SQL_PLS && one_of(first, "Nn"))) && next == '\'') {
            advance(lexer);
            return quoted(lexer, '\'', one_of(first, "Ee"));
        }
        if (SQL_PLS && first == '_') {
            unsigned length = 0;
            while ((lexer->lookahead >= 'A' && lexer->lookahead <= 'Z') ||
                   (lexer->lookahead >= 'a' && lexer->lookahead <= 'z') ||
                   (lexer->lookahead >= '0' && lexer->lookahead <= '9')) {
                advance(lexer);
                length++;
            }
            if (length < 2 || lexer->lookahead != '\'') return false;
            advance(lexer);
            return quoted(lexer, '\'', false);
        }
        if (SQL_PLS && one_of(first, "Qq") && next == '\'') {
            advance(lexer);
            int32_t end = lexer->lookahead;
            if (lexer->eof(lexer) || one_of(end, " \t\r\n")) return false;
            switch (end) {
                case '[': end = ']'; break;
                case '{': end = '}'; break;
                case '(': end = ')'; break;
                case '<': end = '>'; break;
            }
            advance(lexer);
            while (!lexer->eof(lexer)) {
                int32_t ch = lexer->lookahead;
                advance(lexer);
                if (ch == end && lexer->lookahead == '\'') {
                    advance(lexer);
                    break;
                }
            }
            return true;
        }
    }
    const char *operators = SQL_PLS ? "*/+-%<>!=~" : "*+-%<>!=&|~^/";
    if (!valid[OPERATOR] || !one_of(first, operators)) return false;
    lexer->result_symbol = OPERATOR;
    while (one_of(lexer->lookahead, operators)) advance(lexer);
    return true;
}
