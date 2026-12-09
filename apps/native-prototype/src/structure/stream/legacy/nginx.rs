//! Nginx stream grammar (CodeMirror legacy mode, MIT).

use super::css::Mode;
use super::{Cursor, Kind, ascii_word, whitespace};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Context {
    Block,
    Rule,
    Media,
    MediaBlock,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Token {
    Plain,
    Open,
    Close,
    Semicolon,
    Media,
    Comment,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    context: Vec<Context>,
    mode: Mode,
    sgml_comment: bool,
    pending_low: bool,
    starts_inside_scalar: bool,
    leading_surrogate: Option<Kind>,
}

impl State {
    pub(super) fn checkpointable(&self) -> bool {
        self.context.len() <= 64
    }

    pub(super) fn starts_inside_scalar(&self) -> bool {
        self.starts_inside_scalar
    }

    pub(super) fn leading_surrogate(&self) -> Option<Kind> {
        self.leading_surrogate
    }

    pub(super) fn indent(&self, after: &str, unit: i32) -> i32 {
        let mut depth = self.context.len() as i32;
        if after.starts_with('}') {
            depth -= if self.context.last() == Some(&Context::Rule) {
                2
            } else {
                1
            };
        }
        depth * unit
    }

    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let start = c.pos;
        self.starts_inside_scalar = std::mem::take(&mut self.pending_low) && start != 0;
        self.leading_surrogate = None;
        if whitespace(c) {
            return None;
        }
        let (token, style) = if self.sgml_comment {
            self.sgml(c)
        } else {
            match self.mode {
                Mode::Code => self.code(c, start),
                Mode::Comment => self.comment(c),
                Mode::Literal(quote) => self.literal(c, quote),
                Mode::Url => unreachable!("Nginx never enters URL mode"),
            }
        };
        let current = self.context.last().copied();
        let style = if style == Some(Kind::Word) {
            Some(match current {
                Some(Context::Rule) => Kind::Number,
                None | Some(Context::MediaBlock) => Kind::Tag,
                _ => Kind::Word,
            })
        } else {
            style
        };
        if current == Some(Context::Rule)
            && matches!(token, Token::Open | Token::Close | Token::Semicolon)
        {
            self.context.pop();
        }
        match token {
            Token::Open if current == Some(Context::Media) => {
                *self.context.last_mut().expect("active media block") = Context::MediaBlock;
            }
            Token::Open => self.context.push(Context::Block),
            Token::Close => {
                self.context.pop();
            }
            Token::Media => self.context.push(Context::Media),
            Token::Comment => {}
            _ if current == Some(Context::Block) => self.context.push(Context::Rule),
            _ => {}
        }
        if self.leading_surrogate.is_some() {
            // When a new rule starts at an astral character, its two UTF-16
            // units acquire different styles in the reference stream.
            return Some(Kind::Number);
        }
        style
    }

    fn code(&mut self, c: &mut Cursor<'_>, start: usize) -> (Token, Option<Kind>) {
        if !self.starts_inside_scalar {
            c.take(|ch| ascii_word(ch) || ch == '$');
            let word = &c.line[start..c.pos];
            if KEYWORDS.binary_search(&word).is_ok() {
                return (Token::Plain, Some(Kind::Global));
            }
            if matches!(
                word,
                "http"
                    | "mail"
                    | "events"
                    | "server"
                    | "types"
                    | "location"
                    | "upstream"
                    | "charset_map"
                    | "limit_except"
                    | "if"
                    | "geo"
                    | "map"
                    | "include"
                    | "root"
                    | "server_name"
                    | "listen"
                    | "internal"
                    | "proxy_pass"
                    | "memcached_pass"
                    | "fastcgi_pass"
                    | "try_files"
            ) {
                return (Token::Plain, Some(Kind::ControlKeyword));
            }
            if self.context.last() == Some(&Context::Block)
                && c.peek().is_some_and(|ch| ch.len_utf16() == 2)
            {
                if c.pos > start {
                    self.pending_low = true;
                    return (Token::Plain, Some(Kind::Word));
                }
                self.leading_surrogate = Some(Kind::Word);
            }
        }
        match c.next() {
            Some('@') => {
                c.take(argument);
                let kind = if &c.line[start..c.pos] == "@media" {
                    Token::Media
                } else {
                    Token::Plain
                };
                (kind, Some(Kind::Directive))
            }
            Some('/') if c.eat("*") => self.comment(c),
            Some('<') if c.eat("!") => self.sgml(c),
            Some('=') => (Token::Plain, None),
            Some('~' | '|') if c.eat("=") => (Token::Plain, None),
            Some(quote @ ('"' | '\'')) => self.literal(c, quote),
            Some('#') => {
                c.end();
                (Token::Comment, Some(Kind::Comment))
            }
            Some('!') => {
                whitespace(c);
                c.take(ascii_word);
                (Token::Plain, Some(Kind::Global))
            }
            Some(ch) if ch.is_ascii_digit() => {
                c.take(|ch| ascii_word(ch) || matches!(ch, '.' | '%'));
                (Token::Plain, Some(Kind::Number))
            }
            Some('{') => (Token::Open, None),
            Some('}') => (Token::Close, None),
            Some(';') => (Token::Semicolon, None),
            Some(',' | '.' | '+' | '>' | '*' | '/' | ':' | '[' | ']') => (Token::Plain, None),
            _ => {
                c.take(argument);
                (Token::Plain, Some(Kind::Word))
            }
        }
    }

    fn comment(&mut self, c: &mut Cursor<'_>) -> (Token, Option<Kind>) {
        self.mode.comment(c);
        (Token::Comment, Some(Kind::Comment))
    }

    fn literal(&mut self, c: &mut Cursor<'_>, quote: char) -> (Token, Option<Kind>) {
        self.mode.literal(c, quote);
        (Token::Plain, Some(Kind::String))
    }

    fn sgml(&mut self, c: &mut Cursor<'_>) -> (Token, Option<Kind>) {
        if let Some(end) = c.rest().find("-->") {
            c.pos += end + 3;
            self.sgml_comment = false;
        } else {
            c.end();
            self.sgml_comment = true;
        }
        (Token::Comment, Some(Kind::Comment))
    }
}

fn argument(ch: char) -> bool {
    ascii_word(ch) || matches!(ch, '\\' | '-')
}

const KEYWORDS: &[&str] = &[
    "accept_mutex",
    "accept_mutex_delay",
    "access_log",
    "add_after_body",
    "add_before_body",
    "add_header",
    "addition_types",
    "aio",
    "alias",
    "allow",
    "ancient_browser",
    "ancient_browser_value",
    "auth_basic",
    "auth_basic_user_file",
    "auth_http",
    "auth_http_header",
    "auth_http_timeout",
    "autoindex",
    "autoindex_exact_size",
    "autoindex_localtime",
    "break",
    "charset",
    "charset_types",
    "client_body_buffer_size",
    "client_body_in_file_only",
    "client_body_in_single_buffer",
    "client_body_temp_path",
    "client_body_timeout",
    "client_header_buffer_size",
    "client_header_timeout",
    "client_max_body_size",
    "connection_pool_size",
    "create_full_put_path",
    "daemon",
    "dav_access",
    "dav_methods",
    "debug_connection",
    "debug_points",
    "default_type",
    "degradation",
    "degrade",
    "deny",
    "devpoll_changes",
    "devpoll_events",
    "directio",
    "directio_alignment",
    "empty_gif",
    "env",
    "epoll_events",
    "error_log",
    "eventport_events",
    "expires",
    "fastcgi_bind",
    "fastcgi_buffer_size",
    "fastcgi_buffers",
    "fastcgi_busy_buffers_size",
    "fastcgi_cache",
    "fastcgi_cache_key",
    "fastcgi_cache_methods",
    "fastcgi_cache_min_uses",
    "fastcgi_cache_path",
    "fastcgi_cache_use_stale",
    "fastcgi_cache_valid",
    "fastcgi_catch_stderr",
    "fastcgi_connect_timeout",
    "fastcgi_hide_header",
    "fastcgi_ignore_client_abort",
    "fastcgi_ignore_headers",
    "fastcgi_index",
    "fastcgi_intercept_errors",
    "fastcgi_max_temp_file_size",
    "fastcgi_next_upstream",
    "fastcgi_param",
    "fastcgi_pass_header",
    "fastcgi_pass_request_body",
    "fastcgi_pass_request_headers",
    "fastcgi_read_timeout",
    "fastcgi_send_lowat",
    "fastcgi_send_timeout",
    "fastcgi_split_path_info",
    "fastcgi_store",
    "fastcgi_store_access",
    "fastcgi_temp_file_write_size",
    "fastcgi_temp_path",
    "fastcgi_upstream_fail_timeout",
    "fastcgi_upstream_max_fails",
    "flv",
    "geoip_city",
    "geoip_country",
    "google_perftools_profiles",
    "gzip",
    "gzip_buffers",
    "gzip_comp_level",
    "gzip_disable",
    "gzip_hash",
    "gzip_http_version",
    "gzip_min_length",
    "gzip_no_buffer",
    "gzip_proxied",
    "gzip_static",
    "gzip_types",
    "gzip_vary",
    "gzip_window",
    "if_modified_since",
    "ignore_invalid_headers",
    "image_filter",
    "image_filter_buffer",
    "image_filter_jpeg_quality",
    "image_filter_transparency",
    "imap_auth",
    "imap_capabilities",
    "imap_client_buffer",
    "index",
    "ip_hash",
    "keepalive_requests",
    "keepalive_timeout",
    "kqueue_changes",
    "kqueue_events",
    "large_client_header_buffers",
    "limit_conn",
    "limit_conn_log_level",
    "limit_rate",
    "limit_rate_after",
    "limit_req",
    "limit_req_log_level",
    "limit_req_zone",
    "limit_zone",
    "lingering_time",
    "lingering_timeout",
    "lock_file",
    "log_format",
    "log_not_found",
    "log_subrequest",
    "map_hash_bucket_size",
    "map_hash_max_size",
    "master_process",
    "memcached_bind",
    "memcached_buffer_size",
    "memcached_connect_timeout",
    "memcached_next_upstream",
    "memcached_read_timeout",
    "memcached_send_timeout",
    "memcached_upstream_fail_timeout",
    "memcached_upstream_max_fails",
    "merge_slashes",
    "min_delete_depth",
    "modern_browser",
    "modern_browser_value",
    "msie_padding",
    "msie_refresh",
    "multi_accept",
    "open_file_cache",
    "open_file_cache_errors",
    "open_file_cache_events",
    "open_file_cache_min_uses",
    "open_file_cache_valid",
    "open_log_file_cache",
    "output_buffers",
    "override_charset",
    "perl",
    "perl_modules",
    "perl_require",
    "perl_set",
    "pid",
    "pop3_auth",
    "pop3_capabilities",
    "port_in_redirect",
    "postpone_gzipping",
    "postpone_output",
    "protocol",
    "proxy",
    "proxy_bind",
    "proxy_buffer",
    "proxy_buffer_size",
    "proxy_buffering",
    "proxy_buffers",
    "proxy_busy_buffers_size",
    "proxy_cache",
    "proxy_cache_key",
    "proxy_cache_methods",
    "proxy_cache_min_uses",
    "proxy_cache_path",
    "proxy_cache_use_stale",
    "proxy_cache_valid",
    "proxy_connect_timeout",
    "proxy_headers_hash_bucket_size",
    "proxy_headers_hash_max_size",
    "proxy_hide_header",
    "proxy_ignore_client_abort",
    "proxy_ignore_headers",
    "proxy_intercept_errors",
    "proxy_max_temp_file_size",
    "proxy_method",
    "proxy_next_upstream",
    "proxy_pass_error_message",
    "proxy_pass_header",
    "proxy_pass_request_body",
    "proxy_pass_request_headers",
    "proxy_read_timeout",
    "proxy_redirect",
    "proxy_send_lowat",
    "proxy_send_timeout",
    "proxy_set_body",
    "proxy_set_header",
    "proxy_ssl_session_reuse",
    "proxy_store",
    "proxy_store_access",
    "proxy_temp_file_write_size",
    "proxy_temp_path",
    "proxy_timeout",
    "proxy_upstream_fail_timeout",
    "proxy_upstream_max_fails",
    "random_index",
    "read_ahead",
    "real_ip_header",
    "recursive_error_pages",
    "request_pool_size",
    "reset_timedout_connection",
    "resolver",
    "resolver_timeout",
    "return",
    "rewrite",
    "rewrite_log",
    "rtsig_overflow_events",
    "rtsig_overflow_test",
    "rtsig_overflow_threshold",
    "rtsig_signo",
    "satisfy",
    "secure_link_secret",
    "send_lowat",
    "send_timeout",
    "sendfile",
    "sendfile_max_chunk",
    "server_name_in_redirect",
    "server_names_hash_bucket_size",
    "server_names_hash_max_size",
    "server_tokens",
    "set",
    "set_real_ip_from",
    "smtp_auth",
    "smtp_capabilities",
    "smtp_client_buffer",
    "smtp_greeting_delay",
    "so_keepalive",
    "source_charset",
    "ssi",
    "ssi_ignore_recycled_buffers",
    "ssi_min_file_chunk",
    "ssi_silent_errors",
    "ssi_types",
    "ssi_value_length",
    "ssl",
    "ssl_certificate",
    "ssl_certificate_key",
    "ssl_ciphers",
    "ssl_client_certificate",
    "ssl_crl",
    "ssl_dhparam",
    "ssl_engine",
    "ssl_prefer_server_ciphers",
    "ssl_protocols",
    "ssl_session_cache",
    "ssl_session_timeout",
    "ssl_verify_client",
    "ssl_verify_depth",
    "starttls",
    "stub_status",
    "sub_filter",
    "sub_filter_once",
    "sub_filter_types",
    "tcp_nodelay",
    "tcp_nopush",
    "thread_stack_size",
    "timeout",
    "timer_resolution",
    "types_hash_bucket_size",
    "types_hash_max_size",
    "underscores_in_headers",
    "uninitialized_variable_warn",
    "use",
    "user",
    "userid",
    "userid_domain",
    "userid_expires",
    "userid_mark",
    "userid_name",
    "userid_p3p",
    "userid_path",
    "userid_service",
    "valid_referers",
    "variables_hash_bucket_size",
    "variables_hash_max_size",
    "worker_connections",
    "worker_cpu_affinity",
    "worker_priority",
    "worker_processes",
    "worker_rlimit_core",
    "worker_rlimit_nofile",
    "worker_rlimit_sigpending",
    "worker_threads",
    "working_directory",
    "xclient",
    "xml_entities",
    "xslt_stylesheet",
    "xslt_typesdrew@li229-23",
];
