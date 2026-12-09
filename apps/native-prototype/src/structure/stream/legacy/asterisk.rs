//! Asterisk dialplan (CodeMirror legacy mode, MIT).

use super::{Cursor, Kind, ascii_word, js_space, whitespace};
use std::{collections::HashSet, sync::LazyLock};

static APPLICATIONS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "addqueuemember adsiprog aelsub agentlogin agentmonitoroutgoing agi alarmreceiver amd answer
     authenticate background backgrounddetect bridge busy callcompletioncancel callcompletionrequest
     celgenuserevent changemonitor chanisavail channelredirect chanspy clearhash confbridge
     congestion continuewhile controlplayback dahdiacceptr2call dahdibarge dahdiras dahdiscan
     dahdisendcallreroutingfacility dahdisendkeypadfacility datetime dbdel dbdeltree deadagi dial
     dictate directory disa dumpchan eagi echo endwhile exec execif execiftime exitwhile extenspy
     externalivr festival flash followme forkcdr getcpeid gosub gosubif goto gotoif gotoiftime
     hangup iax2provision ices importvar incomplete ivrdemo jabberjoin jabberleave jabbersend
     jabbersendgroup jabberstatus jack log macro macroexclusive macroexit macroif mailboxexists
     meetme meetmeadmin meetmechanneladmin meetmecount milliwatt minivmaccmess minivmdelete
     minivmgreet minivmmwi minivmnotify minivmrecord mixmonitor monitor morsecode mp3player mset
     musiconhold nbscat nocdr noop odbc odbcfinish originate ospauth ospfinish osplookup ospnext
     page park parkandannounce parkedcall pausemonitor pausequeuemember pickup pickupchan playback
     playtones privacymanager proceeding progress queue queuelog raiseexception read readexten
     readfile receivefax record removequeuemember resetcdr retrydial return ringing sayalpha
     saycountedadj saycountednoun saycountpl saydigits saynumber sayphonetic sayunixtime senddtmf
     sendfax sendimage sendtext sendurl set setamaflags setcallerpres setmusiconhold sipaddheader
     sipdtmfmode sipremoveheader skel slastation slatrunk sms softhangup speechactivategrammar
     speechbackground speechcreate speechdeactivategrammar speechdestroy speechloadgrammar
     speechprocessingsound speechstart speechunloadgrammar stackpop startmusiconhold stopmixmonitor
     stopmonitor stopmusiconhold stopplaytones system testclient testserver transfer tryexec
     trysystem unpausemonitor unpausequeuemember userevent verbose vmauthenticate vmsayname
     voicemail voicemailmain wait waitexten waitfornoise waitforring waitforsilence waitmusiconhold
     waituntil while zapateller"
        .split_ascii_whitespace()
        .collect()
});

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Context {
    #[default]
    Dialplan,
    Assignment,
    Extension,
    Priority,
    Application,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    context: Context,
    block_comment: bool,
    same: bool,
    include: bool,
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if whitespace(c) {
            return None;
        }
        let start = c.pos;
        Some(match self.context {
            Context::Assignment => {
                c.take(|ch| !js_space(ch));
                if matches!(&c.line[start..c.pos], "=" | "=>") {
                    self.context = Context::Extension;
                    Kind::Strong
                } else {
                    self.context = Context::Dialplan;
                    c.end();
                    Kind::Error
                }
            }
            Context::Extension => {
                c.take(|ch| ch != ',');
                self.context = Context::Priority;
                if std::mem::take(&mut self.include) {
                    c.end();
                    self.context = Context::Dialplan;
                }
                if std::mem::take(&mut self.same) {
                    self.context = Context::Application;
                }
                if c.pos == start {
                    return self.token(c);
                }
                Kind::Tag
            }
            Context::Priority => {
                self.context = Context::Application;
                c.next();
                if self.same {
                    return None;
                }
                c.take(|ch| ch != ',');
                Kind::Number
            }
            Context::Application => {
                c.take(|ch| ch == ',');
                if &c.line[start..c.pos] == "," {
                    return None;
                }
                c.take(ascii_word);
                if c.pos == start {
                    self.context = Context::Dialplan;
                    return self.token(c);
                }
                self.context = Context::Dialplan;
                let app = super::ascii_lower(&c.line[start..c.pos]);
                return APPLICATIONS
                    .contains(app.as_ref())
                    .then_some(Kind::Definition);
            }
            Context::Dialplan => return self.dialplan(c, start),
        })
    }

    fn dialplan(&mut self, c: &mut Cursor<'_>, start: usize) -> Option<Kind> {
        if self.block_comment {
            if let Some(close) = c.rest().find("--;") {
                c.pos += close + 3;
                self.block_comment = false;
            } else {
                c.end();
            }
            return Some(Kind::Comment);
        }
        let ch = c.next()?;
        Some(match ch {
            ';' => {
                if c.eat("--") && c.peek() != Some('-') {
                    self.block_comment = true;
                } else {
                    c.end();
                }
                Kind::Comment
            }
            '[' => {
                skip_to(c, ']');
                c.eat("]");
                Kind::Heading
            }
            '"' | '\'' => {
                skip_to(c, ch);
                if ch == '"' { Kind::String } else { Kind::Value }
            }
            '$' if c.peek() == Some('{') => {
                skip_to(c, '}');
                c.eat("}");
                Kind::Property
            }
            _ => {
                c.take(ascii_word);
                let word = &c.line[start..c.pos];
                match word {
                    "#include" | "#exec" => {
                        c.end();
                        Kind::Strong
                    }
                    "exten" | "same" | "include" | "switch" | "ignorepat" => {
                        self.same |= word == "same";
                        self.include |= matches!(word, "include" | "switch" | "ignorepat");
                        self.context = Context::Assignment;
                        Kind::Atom
                    }
                    _ => return None,
                }
            }
        })
    }
}

fn skip_to(c: &mut Cursor<'_>, marker: char) {
    if let Some(offset) = c.rest().find(marker) {
        c.pos += offset;
    }
}
