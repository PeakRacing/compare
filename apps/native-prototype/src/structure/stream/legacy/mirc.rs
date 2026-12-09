//! mIRC stream grammar (CodeMirror legacy mode, MIT).

use super::{Cursor, Kind, ascii_lower, ascii_word, js_space, line_end, whitespace};
use std::{borrow::Cow, collections::HashSet, sync::LazyLock};

static SPECIALS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "$! $$ $& $? $+ $abook $abs $active $activecid $activewid $address $addtok $agent $agentname
     $agentstat $agentver $alias $and $anick $ansi2mirc $aop $appactive $appstate $asc $asctime
     $asin $atan $avoice $away $awaymsg $awaytime $banmask $base $bfind $binoff $biton $bnick $bvar
     $bytes $calc $cb $cd $ceil $chan $chanmodes $chantypes $chat $chr $cid $clevel $click $cmdbox
     $cmdline $cnick $color $com $comcall $comchan $comerr $compact $compress $comval $cos $count
     $cr $crc $creq $crlf $ctime $ctimer $ctrlenter $date $day $daylight $dbuh $dbuw $dccignore
     $dccport $dde $ddename $debug $decode $decompress $deltok $devent $dialog $did $didreg $didtok
     $didwm $disk $dlevel $dll $dllcall $dname $dns $duration $ebeeps $editbox $emailaddr $encode
     $error $eval $event $exist $feof $ferr $fgetc $file $filename $filtered $finddir $finddirn
     $findfile $findfilen $findtok $fline $floor $fopen $fread $fserve $fulladdress $fulldate
     $fullname $fullscreen $get $getdir $getdot $gettok $gmt $group $halted $hash $height $hfind
     $hget $highlight $hnick $hotline $hotlinepos $ial $ialchan $ibl $idle $iel $ifmatch $ignore
     $iif $iil $inelipse $ini $inmidi $inpaste $inpoly $input $inrect $inroundrect $insong $instok
     $int $inwave $ip $isalias $isbit $isdde $isdir $isfile $isid $islower $istok $isupper $keychar
     $keyrpt $keyval $knick $lactive $lactivecid $lactivewid $left $len $level $lf $line $lines
     $link $lock $locked $log $logstamp $logstampfmt $longfn $longip $lower $ltimer $maddress $mask
     $matchkey $matchtok $md5 $me $menu $menubar $menucontext $menutype $mid $middir $mircdir
     $mircexe $mircini $mklogfn $mnick $mode $modefirst $modelast $modespl $mouse $msfile $network
     $newnick $nick $nofile $nopath $noqt $not $notags $notify $null $numeric $numok $oline $onpoly
     $opnick $or $ord $os $passivedcc $pic $play $pnick $port $portable $portfree $pos $prefix
     $prop $protect $puttok $qt $query $rand $r $rawmsg $read $readomo $readn $regex $regml $regsub
     $regsubex $remove $remtok $replace $replacex $reptok $result $rgb $right $round $scid $scon
     $script $scriptdir $scriptline $sdir $send $server $serverip $sfile $sha1 $shortfn $show
     $signal $sin $site $sline $snick $snicks $snotify $sock $sockbr $sockerr $sockname $sorttok
     $sound $sqrt $ssl $sreq $sslready $status $strip $str $stripped $syle $submenu $switchbar $tan
     $target $ticks $time $timer $timestamp $timestampfmt $timezone $tip $titlebar $toolbar
     $treebar $trust $ulevel $ulist $upper $uptime $url $usermode $v1 $v2 $var $vcmd $vcmdstat
     $vcmdver $version $vnick $vol $wid $width $wildsite $wildtok $window $wrap $xor"
        .split_ascii_whitespace()
        .collect()
});
static KEYWORDS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "abook ajinvite alias aline ame amsg anick aop auser autojoin avoice away background ban bcopy
     beep bread break breplace bset btrunc bunset bwrite channel clear clearall cline clipboard
     close cnick color comclose comopen comreg continue copy creq ctcpreply ctcps dcc dccserver dde
     ddeserver debug dec describe dialog did didtok disable disconnect dlevel dline dll dns
     dqwindow drawcopy drawdot drawfill drawline drawpic drawrect drawreplace drawrot drawsave
     drawscroll drawtext ebeeps echo editbox emailaddr enable events exit fclose filter findtext
     finger firewall flash flist flood flush flushini font fopen fseek fsend fserve fullname fwrite
     ghide gload gmove gopts goto gplay gpoint gqreq groups gshow gsize gstop gtalk gunload hadd
     halt haltdef hdec hdel help hfree hinc hload hmake hop hsave ial ialclear ialmark identd if
     ignore iline inc invite iuser join kick linesep links list load loadbuf localinfo log mdi me
     menubar mkdir mnick mode msg nick noop notice notify omsg onotice part partall pdcc perform
     play playctrl pop protect pvoice qme qmsg query queryn quit raw reload remini remote remove
     rename renwin reseterror resetidle return rlevel rline rmdir run ruser save savebuf saveini
     say scid scon server set showmirc signam sline sockaccept sockclose socklist socklisten
     sockmark sockopen sockpause sockread sockrename sockudp sockwrite sound speak splay sreq strip
     switchbar timer timestamp titlebar tnick tokenize toolbar topic tray treebar ulist unload
     unset unsetall updatenl url uwho var vcadd vcmd vcrem vol while whois window winhelp write
     writeint isalnum isalpha isaop isavoice isban ischan ishop isignore isin isincs isletter
     islower isnotify isnum ison isop isprotect isreg isupper isvoice iswm iswmcs elseif else menu
     nicklist status title icon size option text edit button check radio box scroll combo link tab
     item"
        .split_ascii_whitespace()
        .collect()
});

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Code,
    Comment,
    Unparsed,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    mode: Mode,
    before_parameters: bool,
    in_parameters: bool,
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if whitespace(c) {
            return None;
        }
        match self.mode {
            Mode::Code => self.code(c),
            Mode::Comment => Some(self.comment(c)),
            Mode::Unparsed => Some(self.unparsed(c)),
        }
    }

    fn code(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let before_parameters = std::mem::take(&mut self.before_parameters);
        let start = c.pos;
        let ch = c.next()?;
        Some(match ch {
            '(' if before_parameters => {
                self.in_parameters = true;
                return None;
            }
            ')' => {
                self.in_parameters = false;
                return None;
            }
            '[' | ']' | '{' | '}' | '(' | ',' | '.' => return None,
            '0'..='9' => {
                c.take(|ch| ascii_word(ch) || ch == '.');
                Kind::Number
            }
            '\\' => {
                c.eat("\\");
                if c.peek()
                    .is_some_and(|ch| ch.len_utf16() == 1 && !line_end(ch))
                {
                    c.next();
                }
                Kind::Number
            }
            '/' if c.eat("*") => self.comment(c),
            ';' if raw_start(c) => self.unparsed(c),
            ';' if !self.in_parameters => {
                c.end();
                Kind::Comment
            }
            '"' => {
                c.eat("\"");
                Kind::Global
            }
            '$' => {
                c.take(|ch| ascii_word(ch) || "$.:".contains(ch));
                if SPECIALS.contains(ascii_lower(&c.line[start..c.pos]).as_ref()) {
                    Kind::Global
                } else {
                    self.before_parameters = true;
                    Kind::Meta
                }
            }
            '%' => {
                c.take(|ch| !js_space(ch) && !",()".contains(ch));
                self.before_parameters = true;
                Kind::String
            }
            ch if operator(ch) => {
                c.take(operator);
                Kind::Operator
            }
            _ => {
                c.take(|ch| ascii_word(ch) || "$_{}".contains(ch));
                let word = &c.line[start..c.pos];
                let lower = if word.is_ascii() {
                    ascii_lower(word)
                } else {
                    Cow::Owned(word.to_lowercase())
                };
                if KEYWORDS.contains(lower.as_ref()) {
                    Kind::Global
                } else if matches!(
                    lower.as_ref(),
                    "if" | "elseif"
                        | "else"
                        | "and"
                        | "not"
                        | "or"
                        | "eq"
                        | "ne"
                        | "in"
                        | "ni"
                        | "for"
                        | "foreach"
                        | "while"
                        | "switch"
                ) {
                    self.before_parameters = true;
                    Kind::Global
                } else {
                    return None;
                }
            }
        })
    }

    fn comment(&mut self, c: &mut Cursor<'_>) -> Kind {
        if let Some(end) = c.rest().find("*/") {
            c.pos += end + 2;
            self.mode = Mode::Code;
        } else {
            c.end();
            self.mode = Mode::Comment;
        }
        Kind::Comment
    }

    fn unparsed(&mut self, c: &mut Cursor<'_>) -> Kind {
        let mut closes = 0u8;
        while let Some(ch) = c.next() {
            match ch {
                ';' if closes == 2 => {
                    self.mode = Mode::Code;
                    return Kind::Directive;
                }
                ')' => closes = (closes + 1).min(3),
                ' ' => {}
                _ => closes = 0,
            }
        }
        self.mode = Mode::Unparsed;
        Kind::Directive
    }
}

fn raw_start(c: &mut Cursor<'_>) -> bool {
    if let Some(rest) = c
        .rest()
        .trim_start_matches(' ')
        .strip_prefix('(')
        .and_then(|text| text.trim_start_matches(' ').strip_prefix('('))
    {
        c.pos = c.line.len() - rest.len();
        true
    } else {
        false
    }
}

fn operator(ch: char) -> bool {
    "+-*&%=<>!?^/|".contains(ch)
}
