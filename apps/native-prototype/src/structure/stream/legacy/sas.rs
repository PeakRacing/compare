//! SAS stream grammar (CodeMirror legacy mode, MIT).

use super::{Cursor, Kind, ascii_lower, ascii_word, js_space, whitespace};
use regex::Regex;
use std::{borrow::Cow, sync::LazyLock};

const DATA: u8 = 1;
const PROCEDURE: u8 = 2;
const MACRO: u8 = 4;
const ANY: u8 = 8;

const WORDS: &[(&str, Kind, u8)] = &[
    ("%do", Kind::Definition, MACRO),
    ("%do;", Kind::Definition, MACRO),
    ("%else", Kind::Definition, MACRO),
    ("%else;", Kind::Definition, MACRO),
    ("%end", Kind::Definition, MACRO),
    ("%end;", Kind::Definition, MACRO),
    ("%eval", Kind::Definition, ANY),
    ("%global", Kind::Definition, ANY),
    ("%if", Kind::Definition, MACRO),
    ("%let", Kind::Definition, ANY),
    ("%macro", Kind::Meta, ANY),
    ("%mend", Kind::Meta, ANY),
    ("%put", Kind::Definition, ANY),
    ("%sysfunc", Kind::Definition, ANY),
    ("%then", Kind::Definition, MACRO),
    ("&sysbuffr", Kind::Word, ANY),
    ("&syscc", Kind::Word, ANY),
    ("&syscharwidth", Kind::Word, ANY),
    ("&syscmd", Kind::Word, ANY),
    ("&sysdate", Kind::Word, ANY),
    ("&sysdate9", Kind::Word, ANY),
    ("&sysday", Kind::Word, ANY),
    ("&sysdevic", Kind::Word, ANY),
    ("&sysdmg", Kind::Word, ANY),
    ("&sysdsn", Kind::Word, ANY),
    ("&sysencoding", Kind::Word, ANY),
    ("&sysenv", Kind::Word, ANY),
    ("&syserr", Kind::Word, ANY),
    ("&syserrortext", Kind::Word, ANY),
    ("&sysfilrc", Kind::Word, ANY),
    ("&syshostname", Kind::Word, ANY),
    ("&sysindex", Kind::Word, ANY),
    ("&sysinfo", Kind::Word, ANY),
    ("&sysjobid", Kind::Word, ANY),
    ("&syslast", Kind::Word, ANY),
    ("&syslckrc", Kind::Word, ANY),
    ("&syslibrc", Kind::Word, ANY),
    ("&syslogapplname", Kind::Word, ANY),
    ("&sysmacroname", Kind::Word, ANY),
    ("&sysmenv", Kind::Word, ANY),
    ("&sysmsg", Kind::Word, ANY),
    ("&sysncpu", Kind::Word, ANY),
    ("&sysodspath", Kind::Word, ANY),
    ("&sysparm", Kind::Word, ANY),
    ("&syspbuff", Kind::Word, ANY),
    ("&sysprocessid", Kind::Word, ANY),
    ("&sysprocessname", Kind::Word, ANY),
    ("&sysprocname", Kind::Word, ANY),
    ("&sysrc", Kind::Word, ANY),
    ("&sysscp", Kind::Word, ANY),
    ("&sysscpl", Kind::Word, ANY),
    ("&syssite", Kind::Word, ANY),
    ("&sysstartid", Kind::Word, ANY),
    ("&sysstartname", Kind::Word, ANY),
    ("&systcpiphostname", Kind::Word, ANY),
    ("&systime", Kind::Word, ANY),
    ("&sysuserid", Kind::Word, ANY),
    ("&sysver", Kind::Word, ANY),
    ("&sysvlong", Kind::Word, ANY),
    ("&sysvlong4", Kind::Word, ANY),
    ("&syswarningtext", Kind::Word, ANY),
    ("10", Kind::Definition, DATA | PROCEDURE),
    ("25", Kind::Definition, DATA | PROCEDURE),
    ("5", Kind::Definition, DATA | PROCEDURE),
    ("50", Kind::Definition, DATA | PROCEDURE),
    ("75", Kind::Definition, DATA | PROCEDURE),
    ("90", Kind::Definition, DATA | PROCEDURE),
    ("95", Kind::Definition, DATA | PROCEDURE),
    ("99)", Kind::Definition, DATA | PROCEDURE),
    ("_all_", Kind::Definition, DATA | PROCEDURE),
    ("_character_", Kind::Definition, DATA | PROCEDURE),
    ("_cmd_", Kind::Definition, DATA | PROCEDURE),
    ("_error_", Kind::Definition, DATA),
    ("_freq_", Kind::Definition, DATA | PROCEDURE),
    ("_i_", Kind::Definition, DATA | PROCEDURE),
    ("_infile_", Kind::Definition, DATA | PROCEDURE),
    ("_last_", Kind::Definition, DATA | PROCEDURE),
    ("_msg_", Kind::Definition, DATA | PROCEDURE),
    ("_n_", Kind::Definition, DATA),
    ("_null_", Kind::Definition, DATA | PROCEDURE),
    ("_numeric_", Kind::Definition, DATA | PROCEDURE),
    ("_temporary_", Kind::Definition, DATA | PROCEDURE),
    ("_type_", Kind::Definition, DATA | PROCEDURE),
    ("abort", Kind::Definition, DATA | PROCEDURE),
    ("abs", Kind::Definition, DATA | PROCEDURE),
    ("addr", Kind::Definition, DATA | PROCEDURE),
    ("adjrsq", Kind::Definition, DATA | PROCEDURE),
    ("airy", Kind::Definition, DATA | PROCEDURE),
    ("alpha", Kind::Definition, DATA | PROCEDURE),
    ("alter", Kind::Definition, DATA | PROCEDURE),
    ("altlog", Kind::Definition, DATA | PROCEDURE),
    ("altprint", Kind::Definition, DATA | PROCEDURE),
    ("and", Kind::Operator, DATA | PROCEDURE),
    ("arcos", Kind::Definition, DATA | PROCEDURE),
    ("array", Kind::Definition, DATA | PROCEDURE),
    ("arsin", Kind::Definition, DATA | PROCEDURE),
    ("as", Kind::Definition, DATA | PROCEDURE),
    ("atan", Kind::Definition, DATA | PROCEDURE),
    ("attrc", Kind::Definition, DATA | PROCEDURE),
    ("attrib", Kind::Definition, DATA | PROCEDURE),
    ("attrn", Kind::Definition, DATA | PROCEDURE),
    ("authserver", Kind::Definition, DATA | PROCEDURE),
    ("autoexec", Kind::Definition, DATA | PROCEDURE),
    ("awscontrol", Kind::Definition, DATA | PROCEDURE),
    ("awsdef", Kind::Definition, DATA | PROCEDURE),
    ("awsmenu", Kind::Definition, DATA | PROCEDURE),
    ("awsmenumerge", Kind::Definition, DATA | PROCEDURE),
    ("awstitle", Kind::Definition, DATA | PROCEDURE),
    ("backward", Kind::Definition, DATA | PROCEDURE),
    ("band", Kind::Definition, DATA | PROCEDURE),
    ("base", Kind::Definition, DATA | PROCEDURE),
    ("betainv", Kind::Definition, DATA | PROCEDURE),
    ("between", Kind::Definition, DATA | PROCEDURE),
    ("blocksize", Kind::Definition, DATA | PROCEDURE),
    ("blshift", Kind::Definition, DATA | PROCEDURE),
    ("bnot", Kind::Definition, DATA | PROCEDURE),
    ("bor", Kind::Definition, DATA | PROCEDURE),
    ("brshift", Kind::Definition, DATA | PROCEDURE),
    ("bufno", Kind::Definition, DATA | PROCEDURE),
    ("bufsize", Kind::Definition, DATA | PROCEDURE),
    ("bxor", Kind::Definition, DATA | PROCEDURE),
    ("by", Kind::Definition, DATA | PROCEDURE),
    ("byerr", Kind::Definition, DATA | PROCEDURE),
    ("byline", Kind::Definition, DATA | PROCEDURE),
    ("byte", Kind::Definition, DATA | PROCEDURE),
    ("calculated", Kind::Definition, DATA | PROCEDURE),
    ("call", Kind::Definition, DATA | PROCEDURE),
    ("cancel", Kind::Definition, DATA),
    ("cards", Kind::Definition, DATA | PROCEDURE),
    ("cards4", Kind::Definition, DATA | PROCEDURE),
    ("catcache", Kind::Definition, DATA | PROCEDURE),
    ("cbufno", Kind::Definition, DATA | PROCEDURE),
    ("cdf", Kind::Definition, DATA | PROCEDURE),
    ("ceil", Kind::Definition, DATA | PROCEDURE),
    ("center", Kind::Definition, DATA | PROCEDURE),
    ("cexist", Kind::Definition, DATA | PROCEDURE),
    ("change", Kind::Definition, DATA | PROCEDURE),
    ("chisq", Kind::Definition, DATA | PROCEDURE),
    ("cinv", Kind::Definition, DATA | PROCEDURE),
    ("class", Kind::Definition, DATA | PROCEDURE),
    ("cleanup", Kind::Definition, DATA | PROCEDURE),
    ("close", Kind::Definition, DATA | PROCEDURE),
    ("cnonct", Kind::Definition, DATA | PROCEDURE),
    ("cntllev", Kind::Definition, DATA | PROCEDURE),
    ("coalesce", Kind::Definition, DATA | PROCEDURE),
    ("codegen", Kind::Definition, DATA | PROCEDURE),
    ("col", Kind::Definition, DATA | PROCEDURE),
    ("collate", Kind::Definition, DATA | PROCEDURE),
    ("collin", Kind::Definition, DATA | PROCEDURE),
    ("column", Kind::Definition, DATA | PROCEDURE),
    ("comamid", Kind::Definition, DATA | PROCEDURE),
    ("comaux1", Kind::Definition, DATA | PROCEDURE),
    ("comaux2", Kind::Definition, DATA | PROCEDURE),
    ("comdef", Kind::Definition, DATA | PROCEDURE),
    ("compbl", Kind::Definition, DATA | PROCEDURE),
    ("compound", Kind::Definition, DATA | PROCEDURE),
    ("compress", Kind::Definition, DATA | PROCEDURE),
    ("config", Kind::Definition, DATA | PROCEDURE),
    ("continue", Kind::Definition, DATA | PROCEDURE),
    ("convert", Kind::Definition, DATA | PROCEDURE),
    ("cos", Kind::Definition, DATA | PROCEDURE),
    ("cosh", Kind::Definition, DATA | PROCEDURE),
    ("cpuid", Kind::Definition, DATA | PROCEDURE),
    ("create", Kind::Definition, DATA | PROCEDURE),
    ("cross", Kind::Definition, DATA | PROCEDURE),
    ("crosstab", Kind::Definition, DATA | PROCEDURE),
    ("css", Kind::Definition, DATA | PROCEDURE),
    ("curobs", Kind::Definition, DATA | PROCEDURE),
    ("cv", Kind::Definition, DATA | PROCEDURE),
    ("daccdb", Kind::Definition, DATA | PROCEDURE),
    ("daccdbsl", Kind::Definition, DATA | PROCEDURE),
    ("daccsl", Kind::Definition, DATA | PROCEDURE),
    ("daccsyd", Kind::Definition, DATA | PROCEDURE),
    ("dacctab", Kind::Definition, DATA | PROCEDURE),
    ("dairy", Kind::Definition, DATA | PROCEDURE),
    ("data", Kind::Definition, PROCEDURE),
    ("datalines", Kind::Definition, DATA | PROCEDURE),
    ("datalines4", Kind::Definition, DATA | PROCEDURE),
    ("datejul", Kind::Definition, DATA | PROCEDURE),
    ("datepart", Kind::Definition, DATA | PROCEDURE),
    ("datetime", Kind::Definition, DATA | PROCEDURE),
    ("day", Kind::Definition, DATA | PROCEDURE),
    ("dbcslang", Kind::Definition, DATA | PROCEDURE),
    ("dbcstype", Kind::Definition, DATA | PROCEDURE),
    ("dclose", Kind::Definition, DATA | PROCEDURE),
    ("ddfm", Kind::Definition, DATA | PROCEDURE),
    ("ddm", Kind::Definition, DATA | PROCEDURE),
    ("debug", Kind::Definition, DATA),
    ("delete", Kind::Definition, DATA | PROCEDURE),
    ("delimiter", Kind::Definition, DATA | PROCEDURE),
    ("depdb", Kind::Definition, DATA | PROCEDURE),
    ("depdbsl", Kind::Definition, DATA | PROCEDURE),
    ("depsl", Kind::Definition, DATA | PROCEDURE),
    ("depsyd", Kind::Definition, DATA | PROCEDURE),
    ("deptab", Kind::Definition, DATA | PROCEDURE),
    ("dequote", Kind::Definition, DATA | PROCEDURE),
    ("descending", Kind::Definition, DATA | PROCEDURE),
    ("descript", Kind::Definition, DATA | PROCEDURE),
    ("design=", Kind::Definition, DATA | PROCEDURE),
    ("device", Kind::Definition, DATA | PROCEDURE),
    ("dflang", Kind::Definition, DATA | PROCEDURE),
    ("dhms", Kind::Definition, DATA | PROCEDURE),
    ("dif", Kind::Definition, DATA | PROCEDURE),
    ("digamma", Kind::Definition, DATA | PROCEDURE),
    ("dim", Kind::Definition, DATA | PROCEDURE),
    ("dinfo", Kind::Definition, DATA | PROCEDURE),
    ("display", Kind::Definition, DATA | PROCEDURE),
    ("distinct", Kind::Definition, DATA | PROCEDURE),
    ("dkricond", Kind::Definition, DATA | PROCEDURE),
    ("dkrocond", Kind::Definition, DATA | PROCEDURE),
    ("dlm", Kind::Definition, DATA | PROCEDURE),
    ("dnum", Kind::Definition, DATA | PROCEDURE),
    ("do", Kind::Definition, DATA | PROCEDURE),
    ("do;", Kind::Definition, DATA),
    ("dopen", Kind::Definition, DATA | PROCEDURE),
    ("doptname", Kind::Definition, DATA | PROCEDURE),
    ("doptnum", Kind::Definition, DATA | PROCEDURE),
    ("dread", Kind::Definition, DATA | PROCEDURE),
    ("drop", Kind::Definition, DATA | PROCEDURE),
    ("dropnote", Kind::Definition, DATA | PROCEDURE),
    ("dsname", Kind::Definition, DATA | PROCEDURE),
    ("dsnferr", Kind::Definition, DATA | PROCEDURE),
    ("echo", Kind::Definition, DATA | PROCEDURE),
    ("else", Kind::Definition, DATA | PROCEDURE),
    ("emaildlg", Kind::Definition, DATA | PROCEDURE),
    ("emailid", Kind::Definition, DATA | PROCEDURE),
    ("emailpw", Kind::Definition, DATA | PROCEDURE),
    ("emailserver", Kind::Definition, DATA | PROCEDURE),
    ("emailsys", Kind::Definition, DATA | PROCEDURE),
    ("encrypt", Kind::Definition, DATA | PROCEDURE),
    ("end", Kind::Definition, DATA | PROCEDURE),
    ("end;", Kind::Definition, DATA),
    ("endsas", Kind::Definition, DATA | PROCEDURE),
    ("engine", Kind::Definition, DATA | PROCEDURE),
    ("eof", Kind::Definition, DATA | PROCEDURE),
    ("eov", Kind::Definition, DATA | PROCEDURE),
    ("erf", Kind::Definition, DATA | PROCEDURE),
    ("erfc", Kind::Definition, DATA | PROCEDURE),
    ("error", Kind::Definition, DATA | PROCEDURE),
    ("errorcheck", Kind::Definition, DATA | PROCEDURE),
    ("errors", Kind::Definition, DATA | PROCEDURE),
    ("exist", Kind::Definition, DATA | PROCEDURE),
    ("exp", Kind::Definition, DATA | PROCEDURE),
    ("fappend", Kind::Definition, DATA | PROCEDURE),
    ("fclose", Kind::Definition, DATA | PROCEDURE),
    ("fcol", Kind::Definition, DATA | PROCEDURE),
    ("fdelete", Kind::Definition, DATA | PROCEDURE),
    ("feedback", Kind::Definition, DATA | PROCEDURE),
    ("fetch", Kind::Definition, DATA | PROCEDURE),
    ("fetchobs", Kind::Definition, DATA | PROCEDURE),
    ("fexist", Kind::Definition, DATA | PROCEDURE),
    ("fget", Kind::Definition, DATA | PROCEDURE),
    ("file", Kind::Definition, DATA | PROCEDURE),
    ("fileclose", Kind::Definition, DATA | PROCEDURE),
    ("fileexist", Kind::Definition, DATA | PROCEDURE),
    ("filefmt", Kind::Definition, DATA | PROCEDURE),
    ("filename", Kind::Definition, DATA | PROCEDURE),
    ("fileref", Kind::Definition, DATA | PROCEDURE),
    ("filevar", Kind::Definition, DATA),
    ("finfo", Kind::Definition, DATA),
    ("finv", Kind::Definition, DATA),
    ("fipname", Kind::Definition, DATA),
    ("fipnamel", Kind::Definition, DATA),
    ("fipstate", Kind::Definition, DATA),
    ("first", Kind::Definition, DATA),
    ("firstobs", Kind::Definition, DATA),
    ("floor", Kind::Definition, DATA),
    ("fmterr", Kind::Definition, DATA | PROCEDURE),
    ("fmtsearch", Kind::Definition, DATA | PROCEDURE),
    ("fnonct", Kind::Definition, DATA | PROCEDURE),
    ("fnote", Kind::Definition, DATA | PROCEDURE),
    ("font", Kind::Definition, DATA | PROCEDURE),
    ("fontalias", Kind::Definition, DATA | PROCEDURE),
    ("footnote", Kind::Definition, ANY),
    ("fopen", Kind::Definition, DATA | PROCEDURE),
    ("foptname", Kind::Definition, DATA | PROCEDURE),
    ("foptnum", Kind::Definition, DATA | PROCEDURE),
    ("for", Kind::Definition, DATA),
    ("force", Kind::Definition, DATA | PROCEDURE),
    ("format", Kind::Definition, DATA),
    ("formatted", Kind::Definition, DATA | PROCEDURE),
    ("formchar", Kind::Definition, DATA | PROCEDURE),
    ("formdelim", Kind::Definition, DATA | PROCEDURE),
    ("formdlim", Kind::Definition, DATA | PROCEDURE),
    ("forward", Kind::Definition, DATA | PROCEDURE),
    ("fpoint", Kind::Definition, DATA | PROCEDURE),
    ("fpos", Kind::Definition, DATA | PROCEDURE),
    ("fput", Kind::Definition, DATA | PROCEDURE),
    ("fread", Kind::Definition, DATA | PROCEDURE),
    ("frewind", Kind::Definition, DATA | PROCEDURE),
    ("frlen", Kind::Definition, DATA | PROCEDURE),
    ("from", Kind::Definition, DATA | PROCEDURE),
    ("fsep", Kind::Definition, DATA | PROCEDURE),
    ("fuzz", Kind::Definition, DATA | PROCEDURE),
    ("fwrite", Kind::Definition, DATA | PROCEDURE),
    ("gaminv", Kind::Definition, DATA | PROCEDURE),
    ("gamma", Kind::Definition, DATA | PROCEDURE),
    ("getoption", Kind::Definition, DATA | PROCEDURE),
    ("getvarc", Kind::Definition, DATA | PROCEDURE),
    ("getvarn", Kind::Definition, DATA | PROCEDURE),
    ("go", Kind::Definition, DATA | PROCEDURE),
    ("goto", Kind::Definition, DATA | PROCEDURE),
    ("group", Kind::Definition, DATA | PROCEDURE),
    ("gwindow", Kind::Definition, DATA | PROCEDURE),
    ("hbar", Kind::Definition, DATA | PROCEDURE),
    ("hbound", Kind::Definition, DATA | PROCEDURE),
    ("helpenv", Kind::Definition, DATA | PROCEDURE),
    ("helploc", Kind::Definition, DATA | PROCEDURE),
    ("hms", Kind::Definition, DATA | PROCEDURE),
    ("honorappearance", Kind::Definition, DATA | PROCEDURE),
    ("hosthelp", Kind::Definition, DATA | PROCEDURE),
    ("hostprint", Kind::Definition, DATA | PROCEDURE),
    ("hour", Kind::Definition, DATA | PROCEDURE),
    ("hpct", Kind::Definition, DATA | PROCEDURE),
    ("html", Kind::Definition, DATA | PROCEDURE),
    ("hvar", Kind::Definition, DATA | PROCEDURE),
    ("ibessel", Kind::Definition, DATA | PROCEDURE),
    ("ibr", Kind::Definition, DATA | PROCEDURE),
    ("id", Kind::Definition, DATA | PROCEDURE),
    ("if", Kind::Definition, DATA | PROCEDURE),
    ("index", Kind::Definition, DATA | PROCEDURE),
    ("indexc", Kind::Definition, DATA | PROCEDURE),
    ("indexw", Kind::Definition, DATA | PROCEDURE),
    ("initcmd", Kind::Definition, DATA | PROCEDURE),
    ("initstmt", Kind::Definition, DATA | PROCEDURE),
    ("inner", Kind::Definition, DATA | PROCEDURE),
    ("input", Kind::Definition, DATA | PROCEDURE),
    ("inputc", Kind::Definition, DATA | PROCEDURE),
    ("inputn", Kind::Definition, DATA | PROCEDURE),
    ("inr", Kind::Definition, DATA | PROCEDURE),
    ("insert", Kind::Definition, DATA | PROCEDURE),
    ("int", Kind::Definition, DATA | PROCEDURE),
    ("intck", Kind::Definition, DATA | PROCEDURE),
    ("intnx", Kind::Definition, DATA | PROCEDURE),
    ("into", Kind::Definition, DATA | PROCEDURE),
    ("intrr", Kind::Definition, DATA | PROCEDURE),
    ("invaliddata", Kind::Definition, DATA | PROCEDURE),
    ("irr", Kind::Definition, DATA | PROCEDURE),
    ("is", Kind::Definition, DATA | PROCEDURE),
    ("jbessel", Kind::Definition, DATA | PROCEDURE),
    ("join", Kind::Definition, DATA | PROCEDURE),
    ("juldate", Kind::Definition, DATA | PROCEDURE),
    ("keep", Kind::Definition, DATA | PROCEDURE),
    ("kentb", Kind::Definition, DATA | PROCEDURE),
    ("kurtosis", Kind::Definition, DATA | PROCEDURE),
    ("label", Kind::Definition, DATA | PROCEDURE),
    ("lag", Kind::Definition, DATA | PROCEDURE),
    ("last", Kind::Definition, DATA | PROCEDURE),
    ("lbound", Kind::Definition, DATA | PROCEDURE),
    ("leave", Kind::Definition, DATA | PROCEDURE),
    ("left", Kind::Definition, DATA | PROCEDURE),
    ("length", Kind::Definition, DATA | PROCEDURE),
    ("levels", Kind::Definition, DATA | PROCEDURE),
    ("lgamma", Kind::Definition, DATA | PROCEDURE),
    ("lib", Kind::Definition, DATA | PROCEDURE),
    ("libname", Kind::Definition, ANY),
    ("library", Kind::Definition, DATA | PROCEDURE),
    ("libref", Kind::Definition, DATA | PROCEDURE),
    ("line", Kind::Definition, DATA | PROCEDURE),
    ("linesize", Kind::Definition, DATA | PROCEDURE),
    ("link", Kind::Definition, DATA | PROCEDURE),
    ("list", Kind::Definition, DATA | PROCEDURE),
    ("log", Kind::Definition, DATA | PROCEDURE),
    ("log10", Kind::Definition, DATA | PROCEDURE),
    ("log2", Kind::Definition, DATA | PROCEDURE),
    ("logpdf", Kind::Definition, DATA | PROCEDURE),
    ("logpmf", Kind::Definition, DATA | PROCEDURE),
    ("logsdf", Kind::Definition, DATA | PROCEDURE),
    ("lostcard", Kind::Definition, DATA | PROCEDURE),
    ("lowcase", Kind::Definition, DATA | PROCEDURE),
    ("lrecl", Kind::Definition, DATA | PROCEDURE),
    ("ls", Kind::Definition, DATA | PROCEDURE),
    ("macro", Kind::Definition, DATA | PROCEDURE),
    ("macrogen", Kind::Definition, DATA | PROCEDURE),
    ("maps", Kind::Definition, DATA | PROCEDURE),
    ("mautosource", Kind::Definition, DATA | PROCEDURE),
    ("max", Kind::Definition, DATA | PROCEDURE),
    ("maxdec", Kind::Definition, DATA | PROCEDURE),
    ("maxr", Kind::Definition, DATA | PROCEDURE),
    ("mdy", Kind::Definition, DATA | PROCEDURE),
    ("mean", Kind::Definition, DATA | PROCEDURE),
    ("measures", Kind::Definition, DATA | PROCEDURE),
    ("median", Kind::Definition, DATA | PROCEDURE),
    ("memtype", Kind::Definition, DATA | PROCEDURE),
    ("merge", Kind::Definition, DATA | PROCEDURE),
    ("merror", Kind::Definition, DATA | PROCEDURE),
    ("min", Kind::Definition, DATA | PROCEDURE),
    ("minute", Kind::Definition, DATA | PROCEDURE),
    ("missing", Kind::Definition, DATA | PROCEDURE),
    ("missover", Kind::Definition, DATA | PROCEDURE),
    ("mlogic", Kind::Definition, DATA | PROCEDURE),
    ("mod", Kind::Definition, DATA | PROCEDURE),
    ("mode", Kind::Definition, DATA | PROCEDURE),
    ("model", Kind::Definition, DATA | PROCEDURE),
    ("modify", Kind::Definition, DATA | PROCEDURE),
    ("month", Kind::Definition, DATA | PROCEDURE),
    ("mopen", Kind::Definition, DATA | PROCEDURE),
    ("mort", Kind::Definition, DATA | PROCEDURE),
    ("mprint", Kind::Definition, DATA | PROCEDURE),
    ("mrecall", Kind::Definition, DATA | PROCEDURE),
    ("msglevel", Kind::Definition, DATA | PROCEDURE),
    ("msymtabmax", Kind::Definition, DATA | PROCEDURE),
    ("mvarsize", Kind::Definition, DATA | PROCEDURE),
    ("myy", Kind::Definition, DATA | PROCEDURE),
    ("n", Kind::Definition, DATA | PROCEDURE),
    ("nest", Kind::Definition, DATA | PROCEDURE),
    ("nesting", Kind::Definition, DATA),
    ("netpv", Kind::Definition, DATA | PROCEDURE),
    ("new", Kind::Definition, DATA | PROCEDURE),
    ("news", Kind::Definition, DATA | PROCEDURE),
    ("nmiss", Kind::Definition, DATA | PROCEDURE),
    ("no", Kind::Definition, DATA | PROCEDURE),
    ("nobatch", Kind::Definition, DATA | PROCEDURE),
    ("nobs", Kind::Definition, DATA | PROCEDURE),
    ("nocaps", Kind::Definition, DATA | PROCEDURE),
    ("nocardimage", Kind::Definition, DATA | PROCEDURE),
    ("nocenter", Kind::Definition, DATA | PROCEDURE),
    ("nocharcode", Kind::Definition, DATA | PROCEDURE),
    ("nocmdmac", Kind::Definition, DATA | PROCEDURE),
    ("nocol", Kind::Definition, DATA | PROCEDURE),
    ("nocum", Kind::Definition, DATA | PROCEDURE),
    ("nodate", Kind::Definition, DATA | PROCEDURE),
    ("nodbcs", Kind::Definition, DATA | PROCEDURE),
    ("nodetails", Kind::Definition, DATA | PROCEDURE),
    ("nodmr", Kind::Definition, DATA | PROCEDURE),
    ("nodms", Kind::Definition, DATA | PROCEDURE),
    ("nodmsbatch", Kind::Definition, DATA | PROCEDURE),
    ("nodup", Kind::Definition, DATA | PROCEDURE),
    ("nodupkey", Kind::Definition, DATA | PROCEDURE),
    ("noduplicates", Kind::Definition, DATA | PROCEDURE),
    ("noechoauto", Kind::Definition, DATA | PROCEDURE),
    ("noequals", Kind::Definition, DATA | PROCEDURE),
    ("noerrorabend", Kind::Definition, DATA | PROCEDURE),
    ("noexitwindows", Kind::Definition, DATA | PROCEDURE),
    ("nofullstimer", Kind::Definition, DATA | PROCEDURE),
    ("noicon", Kind::Definition, DATA | PROCEDURE),
    ("noimplmac", Kind::Definition, DATA | PROCEDURE),
    ("noint", Kind::Definition, DATA | PROCEDURE),
    ("nolist", Kind::Definition, DATA | PROCEDURE),
    ("noloadlist", Kind::Definition, DATA | PROCEDURE),
    ("nomiss", Kind::Definition, DATA | PROCEDURE),
    ("nomlogic", Kind::Definition, DATA | PROCEDURE),
    ("nomprint", Kind::Definition, DATA | PROCEDURE),
    ("nomrecall", Kind::Definition, DATA | PROCEDURE),
    ("nomsgcase", Kind::Definition, DATA | PROCEDURE),
    ("nomstored", Kind::Definition, DATA | PROCEDURE),
    ("nomultenvappl", Kind::Definition, DATA | PROCEDURE),
    ("nonotes", Kind::Definition, DATA | PROCEDURE),
    ("nonumber", Kind::Definition, DATA | PROCEDURE),
    ("noobs", Kind::Definition, DATA | PROCEDURE),
    ("noovp", Kind::Definition, DATA | PROCEDURE),
    ("nopad", Kind::Definition, DATA | PROCEDURE),
    ("nopercent", Kind::Definition, DATA | PROCEDURE),
    ("noprint", Kind::Definition, DATA | PROCEDURE),
    ("noprintinit", Kind::Definition, DATA | PROCEDURE),
    ("normal", Kind::Definition, DATA | PROCEDURE),
    ("norow", Kind::Definition, DATA | PROCEDURE),
    ("norsasuser", Kind::Definition, DATA | PROCEDURE),
    ("nosetinit", Kind::Definition, DATA | PROCEDURE),
    ("nosource2", Kind::Definition, ANY),
    ("nosplash", Kind::Definition, DATA | PROCEDURE),
    ("nosymbolgen", Kind::Definition, DATA | PROCEDURE),
    ("not", Kind::Operator, DATA | PROCEDURE),
    ("note", Kind::Definition, DATA | PROCEDURE),
    ("notes", Kind::Definition, DATA | PROCEDURE),
    ("notitle", Kind::Definition, DATA | PROCEDURE),
    ("notitles", Kind::Definition, DATA | PROCEDURE),
    ("notsorted", Kind::Definition, DATA | PROCEDURE),
    ("noverbose", Kind::Definition, DATA | PROCEDURE),
    ("noxsync", Kind::Definition, DATA | PROCEDURE),
    ("noxwait", Kind::Definition, DATA | PROCEDURE),
    ("npv", Kind::Definition, DATA | PROCEDURE),
    ("null", Kind::Definition, DATA | PROCEDURE),
    ("number", Kind::Definition, DATA | PROCEDURE),
    ("numkeys", Kind::Definition, DATA | PROCEDURE),
    ("nummousekeys", Kind::Definition, DATA | PROCEDURE),
    ("nway", Kind::Definition, DATA | PROCEDURE),
    ("obs", Kind::Definition, DATA | PROCEDURE),
    ("ods", Kind::Definition, ANY),
    ("on", Kind::Definition, DATA | PROCEDURE),
    ("open", Kind::Definition, DATA | PROCEDURE),
    ("option", Kind::Meta, ANY),
    ("options", Kind::Meta, ANY),
    ("order", Kind::Definition, DATA | PROCEDURE),
    ("ordinal", Kind::Definition, DATA | PROCEDURE),
    ("otherwise", Kind::Definition, DATA | PROCEDURE),
    ("out", Kind::Definition, DATA | PROCEDURE),
    ("outer", Kind::Definition, DATA | PROCEDURE),
    ("outp=", Kind::Definition, DATA | PROCEDURE),
    ("output", Kind::Definition, DATA | PROCEDURE),
    ("over", Kind::Definition, DATA | PROCEDURE),
    ("ovp", Kind::Definition, DATA | PROCEDURE),
    ("p(1", Kind::Definition, DATA | PROCEDURE),
    ("pad", Kind::Definition, DATA | PROCEDURE),
    ("pad2", Kind::Definition, DATA | PROCEDURE),
    ("page", Kind::Definition, ANY),
    ("pageno", Kind::Definition, ANY),
    ("pagesize", Kind::Definition, ANY),
    ("paired", Kind::Definition, DATA | PROCEDURE),
    ("parm", Kind::Definition, DATA | PROCEDURE),
    ("parmcards", Kind::Definition, DATA | PROCEDURE),
    ("path", Kind::Definition, DATA | PROCEDURE),
    ("pathdll", Kind::Definition, DATA | PROCEDURE),
    ("pathname", Kind::Definition, DATA | PROCEDURE),
    ("pdf", Kind::Definition, DATA | PROCEDURE),
    ("peek", Kind::Definition, DATA | PROCEDURE),
    ("peekc", Kind::Definition, DATA | PROCEDURE),
    ("pfkey", Kind::Definition, DATA | PROCEDURE),
    ("pgm", Kind::Definition, DATA),
    ("pmf", Kind::Definition, DATA | PROCEDURE),
    ("point", Kind::Definition, DATA | PROCEDURE),
    ("poisson", Kind::Definition, DATA | PROCEDURE),
    ("poke", Kind::Definition, DATA | PROCEDURE),
    ("position", Kind::Definition, DATA | PROCEDURE),
    ("printer", Kind::Definition, DATA | PROCEDURE),
    ("probbeta", Kind::Definition, DATA | PROCEDURE),
    ("probbnml", Kind::Definition, DATA | PROCEDURE),
    ("probchi", Kind::Definition, DATA | PROCEDURE),
    ("probf", Kind::Definition, DATA | PROCEDURE),
    ("probgam", Kind::Definition, DATA | PROCEDURE),
    ("probhypr", Kind::Definition, DATA | PROCEDURE),
    ("probit", Kind::Definition, DATA | PROCEDURE),
    ("probnegb", Kind::Definition, DATA | PROCEDURE),
    ("probnorm", Kind::Definition, DATA | PROCEDURE),
    ("probsig", Kind::Definition, DATA | PROCEDURE),
    ("probt", Kind::Definition, DATA | PROCEDURE),
    ("proc", Kind::Meta, ANY),
    ("procleave", Kind::Definition, DATA | PROCEDURE),
    ("prt", Kind::Definition, DATA | PROCEDURE),
    ("ps", Kind::Definition, DATA | PROCEDURE),
    ("put", Kind::Definition, DATA),
    ("putc", Kind::Definition, DATA),
    ("putn", Kind::Definition, DATA),
    ("pw", Kind::Definition, DATA | PROCEDURE),
    ("pwreq", Kind::Definition, DATA | PROCEDURE),
    ("qtr", Kind::Definition, DATA | PROCEDURE),
    ("quit;", Kind::Meta, ANY),
    ("quote", Kind::Definition, DATA | PROCEDURE),
    ("r", Kind::Definition, DATA | PROCEDURE),
    ("ranbin", Kind::Definition, DATA | PROCEDURE),
    ("rancau", Kind::Definition, DATA | PROCEDURE),
    ("random", Kind::Definition, DATA | PROCEDURE),
    ("ranexp", Kind::Definition, DATA | PROCEDURE),
    ("rangam", Kind::Definition, DATA | PROCEDURE),
    ("range", Kind::Definition, DATA | PROCEDURE),
    ("ranks", Kind::Definition, DATA | PROCEDURE),
    ("rannor", Kind::Definition, DATA | PROCEDURE),
    ("ranpoi", Kind::Definition, DATA | PROCEDURE),
    ("rantbl", Kind::Definition, DATA | PROCEDURE),
    ("rantri", Kind::Definition, DATA | PROCEDURE),
    ("ranuni", Kind::Definition, DATA | PROCEDURE),
    ("rcorr", Kind::Definition, DATA | PROCEDURE),
    ("read", Kind::Definition, DATA | PROCEDURE),
    ("recfm", Kind::Definition, DATA | PROCEDURE),
    ("register", Kind::Definition, DATA | PROCEDURE),
    ("regr", Kind::Definition, DATA | PROCEDURE),
    ("remote", Kind::Definition, DATA | PROCEDURE),
    ("remove", Kind::Definition, DATA | PROCEDURE),
    ("rename", Kind::Definition, DATA | PROCEDURE),
    ("repeat", Kind::Definition, DATA | PROCEDURE),
    ("repeated", Kind::Definition, DATA | PROCEDURE),
    ("replace", Kind::Definition, DATA | PROCEDURE),
    ("resolve", Kind::Definition, DATA | PROCEDURE),
    ("retain", Kind::Definition, DATA | PROCEDURE),
    ("return", Kind::Definition, DATA | PROCEDURE),
    ("reuse", Kind::Definition, DATA | PROCEDURE),
    ("reverse", Kind::Definition, DATA | PROCEDURE),
    ("rewind", Kind::Definition, DATA | PROCEDURE),
    ("right", Kind::Definition, DATA | PROCEDURE),
    ("round", Kind::Definition, DATA | PROCEDURE),
    ("rsquare", Kind::Definition, DATA | PROCEDURE),
    ("rtf", Kind::Definition, DATA | PROCEDURE),
    ("rtrace", Kind::Definition, DATA | PROCEDURE),
    ("rtraceloc", Kind::Definition, DATA | PROCEDURE),
    ("run", Kind::Meta, DATA),
    ("run;", Kind::Meta, ANY),
    ("s", Kind::Definition, DATA | PROCEDURE),
    ("s2", Kind::Definition, DATA | PROCEDURE),
    ("samploc", Kind::Definition, DATA | PROCEDURE),
    ("sasautos", Kind::Definition, DATA | PROCEDURE),
    ("sascontrol", Kind::Definition, DATA | PROCEDURE),
    ("sasfrscr", Kind::Definition, DATA | PROCEDURE),
    ("sasmsg", Kind::Definition, DATA | PROCEDURE),
    ("sasmstore", Kind::Definition, DATA | PROCEDURE),
    ("sasscript", Kind::Definition, DATA | PROCEDURE),
    ("sasuser", Kind::Definition, DATA | PROCEDURE),
    ("saving", Kind::Definition, DATA | PROCEDURE),
    ("scan", Kind::Definition, DATA | PROCEDURE),
    ("sdf", Kind::Definition, DATA | PROCEDURE),
    ("second", Kind::Definition, DATA | PROCEDURE),
    ("select", Kind::Definition, DATA | PROCEDURE),
    ("selection", Kind::Definition, DATA | PROCEDURE),
    ("separated", Kind::Definition, DATA | PROCEDURE),
    ("seq", Kind::Definition, DATA | PROCEDURE),
    ("serror", Kind::Definition, DATA | PROCEDURE),
    ("set", Kind::Definition, DATA | PROCEDURE),
    ("setcomm", Kind::Definition, DATA | PROCEDURE),
    ("setot", Kind::Definition, DATA | PROCEDURE),
    ("sign", Kind::Definition, DATA | PROCEDURE),
    ("simple", Kind::Definition, DATA | PROCEDURE),
    ("sin", Kind::Definition, DATA | PROCEDURE),
    ("sinh", Kind::Definition, DATA | PROCEDURE),
    ("siteinfo", Kind::Definition, DATA | PROCEDURE),
    ("skewness", Kind::Definition, DATA | PROCEDURE),
    ("skip", Kind::Definition, DATA | PROCEDURE),
    ("sle", Kind::Definition, DATA | PROCEDURE),
    ("sls", Kind::Definition, DATA | PROCEDURE),
    ("sortedby", Kind::Definition, DATA | PROCEDURE),
    ("sortpgm", Kind::Definition, DATA | PROCEDURE),
    ("sortseq", Kind::Definition, DATA | PROCEDURE),
    ("sortsize", Kind::Definition, DATA | PROCEDURE),
    ("soundex", Kind::Definition, DATA | PROCEDURE),
    ("source", Kind::Definition, DATA),
    ("source2", Kind::Definition, ANY),
    ("spedis", Kind::Definition, DATA | PROCEDURE),
    ("splashlocation", Kind::Definition, DATA | PROCEDURE),
    ("split", Kind::Definition, DATA | PROCEDURE),
    ("spool", Kind::Definition, DATA | PROCEDURE),
    ("sqrt", Kind::Definition, DATA | PROCEDURE),
    ("stack", Kind::Definition, DATA),
    ("start", Kind::Definition, DATA | PROCEDURE),
    ("std", Kind::Definition, DATA | PROCEDURE),
    ("stderr", Kind::Definition, DATA | PROCEDURE),
    ("stdin", Kind::Definition, DATA | PROCEDURE),
    ("stfips", Kind::Definition, DATA | PROCEDURE),
    ("stimer", Kind::Definition, DATA | PROCEDURE),
    ("stname", Kind::Definition, DATA | PROCEDURE),
    ("stnamel", Kind::Definition, DATA | PROCEDURE),
    ("stop", Kind::Definition, DATA | PROCEDURE),
    ("stopover", Kind::Definition, DATA | PROCEDURE),
    ("sub", Kind::Definition, DATA | PROCEDURE),
    ("subgroup", Kind::Definition, DATA | PROCEDURE),
    ("subpopn", Kind::Definition, DATA | PROCEDURE),
    ("substr", Kind::Definition, DATA | PROCEDURE),
    ("sum", Kind::Definition, DATA | PROCEDURE),
    ("sumwgt", Kind::Definition, DATA | PROCEDURE),
    ("symbol", Kind::Definition, DATA | PROCEDURE),
    ("symbolgen", Kind::Definition, DATA | PROCEDURE),
    ("symget", Kind::Definition, DATA | PROCEDURE),
    ("symput", Kind::Definition, DATA | PROCEDURE),
    ("sysget", Kind::Definition, DATA | PROCEDURE),
    ("sysin", Kind::Definition, DATA | PROCEDURE),
    ("sysleave", Kind::Definition, DATA | PROCEDURE),
    ("sysmsg", Kind::Definition, DATA | PROCEDURE),
    ("sysparm", Kind::Definition, DATA | PROCEDURE),
    ("sysprint", Kind::Definition, DATA | PROCEDURE),
    ("sysprintfont", Kind::Definition, DATA | PROCEDURE),
    ("sysprod", Kind::Definition, DATA | PROCEDURE),
    ("sysrc", Kind::Definition, DATA | PROCEDURE),
    ("system", Kind::Definition, DATA | PROCEDURE),
    ("t", Kind::Definition, DATA | PROCEDURE),
    ("table", Kind::Definition, DATA | PROCEDURE),
    ("tables", Kind::Definition, DATA | PROCEDURE),
    ("tan", Kind::Definition, DATA | PROCEDURE),
    ("tanh", Kind::Definition, DATA | PROCEDURE),
    ("tapeclose", Kind::Definition, DATA | PROCEDURE),
    ("tbufsize", Kind::Definition, DATA | PROCEDURE),
    ("terminal", Kind::Definition, DATA | PROCEDURE),
    ("test", Kind::Definition, DATA | PROCEDURE),
    ("then", Kind::Definition, DATA | PROCEDURE),
    ("timepart", Kind::Definition, DATA | PROCEDURE),
    ("tinv", Kind::Definition, DATA | PROCEDURE),
    ("title", Kind::Definition, ANY),
    ("tnonct", Kind::Definition, DATA | PROCEDURE),
    ("to", Kind::Definition, DATA | PROCEDURE),
    ("today", Kind::Definition, DATA | PROCEDURE),
    ("tol", Kind::Definition, DATA | PROCEDURE),
    ("tooldef", Kind::Definition, DATA | PROCEDURE),
    ("totper", Kind::Definition, DATA | PROCEDURE),
    ("transformout", Kind::Definition, DATA | PROCEDURE),
    ("translate", Kind::Definition, DATA | PROCEDURE),
    ("trantab", Kind::Definition, DATA | PROCEDURE),
    ("tranwrd", Kind::Definition, DATA | PROCEDURE),
    ("trigamma", Kind::Definition, DATA | PROCEDURE),
    ("trim", Kind::Definition, DATA | PROCEDURE),
    ("trimn", Kind::Definition, DATA | PROCEDURE),
    ("trunc", Kind::Definition, DATA | PROCEDURE),
    ("truncover", Kind::Definition, DATA | PROCEDURE),
    ("type", Kind::Definition, DATA | PROCEDURE),
    ("unformatted", Kind::Definition, DATA | PROCEDURE),
    ("uniform", Kind::Definition, DATA | PROCEDURE),
    ("union", Kind::Definition, DATA | PROCEDURE),
    ("until", Kind::Definition, DATA | PROCEDURE),
    ("upcase", Kind::Definition, DATA | PROCEDURE),
    ("update", Kind::Definition, DATA | PROCEDURE),
    ("user", Kind::Definition, DATA | PROCEDURE),
    ("usericon", Kind::Definition, DATA | PROCEDURE),
    ("uss", Kind::Definition, DATA | PROCEDURE),
    ("validate", Kind::Definition, DATA | PROCEDURE),
    ("value", Kind::Definition, DATA | PROCEDURE),
    ("var", Kind::Definition, DATA | PROCEDURE),
    ("varfmt", Kind::Definition, DATA),
    ("varinfmt", Kind::Definition, DATA),
    ("varlabel", Kind::Definition, DATA),
    ("varlen", Kind::Definition, DATA),
    ("varname", Kind::Definition, DATA),
    ("varnum", Kind::Definition, DATA),
    ("varray", Kind::Definition, DATA),
    ("varrayx", Kind::Definition, DATA),
    ("vartype", Kind::Definition, DATA),
    ("verify", Kind::Definition, DATA),
    ("vformat", Kind::Definition, DATA),
    ("vformatd", Kind::Definition, DATA),
    ("vformatdx", Kind::Definition, DATA),
    ("vformatn", Kind::Definition, DATA),
    ("vformatnx", Kind::Definition, DATA),
    ("vformatw", Kind::Definition, DATA),
    ("vformatwx", Kind::Definition, DATA),
    ("vformatx", Kind::Definition, DATA),
    ("view", Kind::Definition, DATA),
    ("vinarray", Kind::Definition, DATA),
    ("vinarrayx", Kind::Definition, DATA),
    ("vinformat", Kind::Definition, DATA),
    ("vinformatd", Kind::Definition, DATA),
    ("vinformatdx", Kind::Definition, DATA),
    ("vinformatn", Kind::Definition, DATA),
    ("vinformatnx", Kind::Definition, DATA),
    ("vinformatw", Kind::Definition, DATA),
    ("vinformatwx", Kind::Definition, DATA),
    ("vinformatx", Kind::Definition, DATA),
    ("vlabel", Kind::Definition, DATA),
    ("vlabelx", Kind::Definition, DATA),
    ("vlength", Kind::Definition, DATA),
    ("vlengthx", Kind::Definition, DATA),
    ("vname", Kind::Definition, DATA),
    ("vnamex", Kind::Definition, DATA),
    ("vnferr", Kind::Definition, DATA),
    ("vtype", Kind::Definition, DATA),
    ("vtypex", Kind::Definition, DATA),
    ("weekday", Kind::Definition, DATA),
    ("weight", Kind::Definition, DATA | PROCEDURE),
    ("when", Kind::Definition, DATA | PROCEDURE),
    ("where", Kind::Definition, DATA | PROCEDURE),
    ("while", Kind::Definition, DATA | PROCEDURE),
    ("wincharset", Kind::Definition, DATA | PROCEDURE),
    ("window", Kind::Definition, DATA | PROCEDURE),
    ("work", Kind::Definition, DATA | PROCEDURE),
    ("workinit", Kind::Definition, DATA | PROCEDURE),
    ("workterm", Kind::Definition, DATA | PROCEDURE),
    ("write", Kind::Definition, DATA | PROCEDURE),
    ("wsum", Kind::Definition, DATA | PROCEDURE),
    ("xsync", Kind::Definition, DATA | PROCEDURE),
    ("xwait", Kind::Definition, DATA | PROCEDURE),
    ("yearcutoff", Kind::Definition, DATA | PROCEDURE),
    ("yes", Kind::Definition, DATA | PROCEDURE),
    ("yyq", Kind::Definition, DATA | PROCEDURE),
    ("zipfips", Kind::Definition, DATA),
    ("zipname", Kind::Definition, DATA),
    ("zipnamel", Kind::Definition, DATA),
    ("zipstate", Kind::Definition, DATA),
];

fn lookup(word: &str) -> Option<(Kind, u8)> {
    let index = WORDS
        .binary_search_by_key(&word, |&(name, _, _)| name)
        .ok()?;
    let (_, style, mask) = WORDS[index];
    Some((style, mask))
}

static FRACTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9]+(?:[eE][+-]?[0-9]+)?").unwrap());
static RADIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[xX][0-9a-fA-F]+|0[0-7]+)").unwrap());
static NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9]*\.?[0-9]*(?:[eE][+-]?[0-9]+)?").unwrap());

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    context: u8,
    next_word: bool,
    quote: Option<char>,
    comment: bool,
    content_start: usize,
    pending_low_surrogate: bool,
    starts_inside_scalar: bool,
    leading_surrogate: Option<Kind>,
}

impl State {
    pub(super) fn starts_inside_scalar(&self) -> bool {
        self.starts_inside_scalar
    }

    pub(super) fn leading_surrogate(&self) -> Option<Kind> {
        self.leading_surrogate
    }

    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let start = c.pos;
        self.starts_inside_scalar = std::mem::take(&mut self.pending_low_surrogate) && start != 0;
        self.leading_surrogate = None;
        if start == 0 {
            self.content_start = c.line.len() - c.line.trim_start_matches(js_space).len();
        }
        if whitespace(c) {
            return None;
        }

        let ch = c.next()?;
        if ch == '/' && c.eat("*") {
            self.comment = true;
            return Some(Kind::Comment);
        }
        if self.comment {
            let star = if ch == '*' && c.peek() == Some('/') {
                Some(0)
            } else {
                c.rest().find('*').map(|offset| offset + 1)
            };
            if let Some(star) = star {
                c.pos += star;
                if c.eat("/") {
                    self.comment = false;
                }
            } else {
                c.end();
            }
            return Some(Kind::Comment);
        }
        if ch == '*' && start == self.content_start {
            c.end();
            return Some(Kind::Comment);
        }
        if let Some(quote) = self.quote {
            if ch == quote {
                self.quote = None;
            } else if let Some(offset) = c.rest().find(quote) {
                c.pos += offset + quote.len_utf8();
                self.quote = None;
            } else {
                c.end();
            }
            return Some(Kind::String);
        }
        if matches!(ch, '\'' | '"') {
            self.quote = Some(ch);
            return Some(Kind::String);
        }
        if ch.is_ascii_digit() || ch == '.' {
            match ch {
                '.' => c.regex(&FRACTION),
                '0' => c.regex(&RADIX),
                _ => c.regex(&NUMBER),
            };
            return Some(Kind::Number);
        }

        if ch.len_utf16() == 2 && !self.starts_inside_scalar {
            // The reference consumes one UTF-16 unit before looking for a
            // data or procedure name. A high surrogate can be its own token.
            if std::mem::take(&mut self.next_word) {
                self.leading_surrogate = Some(Kind::Property);
            } else if self.has(DATA) {
                return self.has(MACRO).then_some(Kind::Atom);
            } else {
                self.leading_surrogate = self.has(MACRO).then_some(Kind::Atom);
                self.starts_inside_scalar = self.leading_surrogate.is_none();
            }
        }

        let head = c.pos;
        if let Some(pair) = c.line.get(start..start + 2) {
            if matches!(pair, "<=" | ">=" | "!=" | "<>") {
                c.next();
                return Some(Kind::Operator);
            }
            if matches!(pair, "eq" | "lt" | "le" | "gt" | "ge" | "in" | "ne" | "or") {
                c.next();
                if c.peek() == Some(' ') {
                    return Some(Kind::Operator);
                }
            } else if "=(:,){}.*<>+-/^[]".contains(ch) {
                return Some(Kind::Operator);
            }
        } else if "=(:,){}.*<>+-/^[]".contains(ch) {
            return Some(Kind::Operator);
        }

        let rest = c.pos;
        c.take(|ch| ascii_word(ch) || "%&;".contains(ch));
        let word = if rest == head {
            Cow::Borrowed(&c.line[start..c.pos])
        } else {
            let mut joined = c.line[start..head].to_owned();
            joined.push_str(&c.line[rest..c.pos]);
            Cow::Owned(joined)
        };
        if rest < c.pos && word.contains('&') {
            return Some(Kind::Word);
        }
        if std::mem::take(&mut self.next_word) {
            c.take(ascii_word);
            if c.peek() == Some('.')
                && let Some(end) = c.rest().find(' ')
            {
                c.pos += end;
            }
            return Some(Kind::Property);
        }

        let lower = if word.is_ascii() {
            ascii_lower(word.as_ref())
        } else {
            Cow::Owned(word.to_lowercase())
        };
        let word = lower.as_ref();
        let known = lookup(word);

        if self.has(DATA) {
            if word == "run;" || match_run(c) {
                self.context &= !DATA;
                return Some(Kind::Meta);
            }
            if c.eat(".") {
                // The reference regex tests the string "undefined" at EOL.
                return Some(if c.peek().is_none_or(ascii_word) {
                    Kind::Property
                } else {
                    Kind::Word
                });
            }
            if c.peek().is_some_and(|ch| ch.len_utf16() == 2) {
                self.pending_low_surrogate = true;
            } else {
                c.next();
            }
            if let Some((style, mask)) = known
                && mask & (DATA | ANY) != 0
            {
                c.pos = byte_at_unit(&c.line[start..], word.len()) + start;
                self.pending_low_surrogate = false;
                return Some(style);
            }
        }
        if self.has(PROCEDURE) {
            if matches!(word, "run;" | "quit;") {
                self.context &= !PROCEDURE;
                return Some(Kind::Meta);
            }
            if let Some((style, mask)) = known
                && mask & (PROCEDURE | ANY) != 0
            {
                c.take(ascii_word);
                return Some(style);
            }
        }
        if self.has(MACRO) {
            if word == "%mend" {
                c.eat(";");
                self.context &= !MACRO;
                return Some(Kind::Meta);
            }
            if let Some((style, mask)) = known
                && mask & (MACRO | ANY) != 0
            {
                c.take(ascii_word);
                return Some(style);
            }
            return Some(Kind::Atom);
        }

        let (style, mask) = known?;
        if !std::mem::take(&mut self.pending_low_surrogate)
            && let Some(last) = c.line[..c.pos].chars().next_back()
        {
            c.pos -= last.len_utf8();
        }
        c.take(ascii_word);
        if let Some(flag) = match word {
            "data" if c.peek() != Some('=') => Some(DATA),
            "proc" => Some(PROCEDURE),
            "%macro" => Some(MACRO),
            _ => None,
        } {
            self.context |= flag;
            self.next_word = true;
            return Some(Kind::Meta);
        }
        if word == "footnote" {
            if c.peek().is_some_and(|ch| matches!(ch, '1'..='9')) {
                c.next();
            }
            return Some(Kind::Definition);
        }
        (mask & (self.context | ANY) != 0).then_some(style)
    }

    fn has(&self, mask: u8) -> bool {
        self.context & mask != 0
    }
}

fn match_run(c: &mut Cursor<'_>) -> bool {
    let Some(rest) = c.rest().strip_prefix("run") else {
        return false;
    };
    if let Some(space) = rest.chars().next().filter(|&ch| js_space(ch))
        && rest[space.len_utf8()..].starts_with(';')
    {
        c.pos += 4 + space.len_utf8();
        true
    } else {
        false
    }
}

fn byte_at_unit(text: &str, mut units: usize) -> usize {
    for (offset, ch) in text.char_indices() {
        let size = ch.len_utf16();
        if units < size {
            return offset;
        }
        units -= size;
    }
    text.len()
}
