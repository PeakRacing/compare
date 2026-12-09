// Generate navigation and indentation samples from the desktop's loaded modes.
import { createRequire } from 'node:module';
import { pathToFileURL } from 'node:url';
import { loadLanguageFor } from '../../apps/desktop/src/editorLanguage.ts';

const require = createRequire(new URL('../../apps/desktop/package.json', import.meta.url));
const load = name => import(pathToFileURL(require.resolve('@codemirror/' + name).replace(/\.cjs$/, '.js')).href);
const [commands, { EditorState }, { Direction }, { forceParsing, getIndentation, syntaxTree }] =
  await Promise.all(['commands', 'state', 'view', 'language'].map(load));

const samples = [
  ['array.apl', "xs←⍳8\nresult←+/∘.×xs\n⍝ 中文🧪", '∘.'],
  ['shape.DYALOG', "⍬ (name \"🧪\") ← ¯3.2 / ⍀ ⌿ ¨ ⍣\n'未结束 · 字符", 'name'],
  ['schema.asn', "Packet ::= SEQUENCE {\n  count INTEGER DEFAULT 4,\n  flag BOOLEAN OPTIONAL\n} -- 🧪", 'INTEGER'],
  ['module.ASN1', "Code ::= [APPLICATION 1] BIT STRING\nraw '1101'B | 'ab'h ^ '77'O\n\"跨行\n  值\" obsolete", '值'],
  ['program.b', ">++[<-,.] >>> 中文🧪\n   >+[--]", '[<'],
  ['counter.BF', ">+ comment   \n  + after\n[>+<-]; ignored", 'after'],
  ['main.cl', "(defun label (value &optional flag)\n  ;; 解释\n  (if flag :ok value))\n#| 注释🧪\n  ) |# #\\Space", '&optional'],
  ['editor.EL', "(let ((x #x2a) (y #b10))\n  (format t \"甲🧪\\\"乙\" x)) ; note", 'format'],
  ['reader.lisp', "#(nil :local #2# #:uninterned |🧪 name|)\n\u0060(a ,@xs #+feature #\\))", 'uninterned'],
  ['counter.4th', "VARIABLE count\n: inc count @ 1+ count ! ;\nINC (. other) \\ 注释🧪", 'inc'],
  ['compile.FORTH', ":NONAME POSTPONE words [ 0xff ] ;\nCONSTANT ready\nREADY S\" 中文🧪\" IF", 'POSTPONE'],
  ['builtins.fth', "CREATE ( ['] swap\n( 中文🧪 )\n.( hello ) 0b11 -4.3e+2 THROW\nINVERT DEPTH DUP", 'hello'],
  ['search.rq', "PREFIX ex: <urn:x>\nSELECT ?标签 $label WHERE {\n  ?标签 ex:a.b :item%20x .\n  FILTER (lang($label) = \"zh\")\n}", '?标签'],
  ['graph.SPARQL', "ASK WHERE { ?s :p [ :q '直\n  连'@zh ] . }\n?a ? <u> ex:a\\-b # 🧪", '连'],
  ['graph.ttl', "@prefix ex: <urn:example> .\n{\n  ex:Thing a ex:Other ;\n    ex:name '中文🧪' .\n}", 'ex:Thing'],
  ['draft.ttl', 'ex:item a ex:Class ; ex:value 1/2 .\n{ ?s ex:path^part [ ex:p "🧪" ] }', '1/2'],
  ['unicode.ttl', 'a ex:t .\n🧪node:term ex:p <urn:value>', 'ex:t'],
  ['window.webidl', "[Exposed=Window]\ninterface App : Error {\n  readonly attribute DOMString label;\n};\n/* 🧪 */ typedef sequence<long> List;", 'DOMString'],
  ['value.WEBIDL', "callback Handler = void (long count);\ntypedef DOMString Text;\nconst double PI = -3.14;\nText implements object;", 'Text;'],
  ['book.dtd', '<?xml version="1.0" ?>\n<!ELEMENT book (title, chapter+)>\n<!ATTLIST book id ID #REQUIRED>\n<!-- 中文🧪\n   -->', 'ATTLIST'],
  ['graph.DTD', '<!DOCTYPE doc [\n<!ELEMENT doc (#PCDATA)>\n<!ENTITY note "跨行\n值">\n]>', '值'],
  ['draft.dtd', '<!ELEMENT doc 🧪name>\n<!ENTITY e "value">', 'name'],
  ['reader.hs', '{-# LANGUAGE OverloadedStrings #-}\nmodule Main where\nimport Data.Text (Text)\ntext = "甲\\\n\\乙" -- 注释🧪\nn = 0x17 + 0o77', 'Text (Text)'],
  ['broken.HS', "f x = {- outer {- inner -}\n中文 -} if x > 0 then 'a' else '\\q'\ng = foo --> 1e-2\nh = 水🧪", 'inner'],
  ['paper.tex', '\\documentclass[11pt]{article}\n\\usepackage{amsmath}\n\\begin{document}\n$\\alpha_2 + x^2$ % 中文🧪\n\\end{document}', 'amsmath'],
  ['paper.LTX', '\\importmodule{notes}{math}\n\\[a_{2} = 1.25 + b\\]\n\\label{sec:proof}\n\n\\ref{sec:proof}', 'label'],
  ['paper.text', '\\cite{author}\n\\begin{align} text\n$$x^2\n\n普通文本🧪 $$y_1$$ \\end{align}', 'cite'],
  ['messages.MBOX', 'From alice@example.test Sat Nov 14\nSubject: 文本🧪\n  folded subject\nTo: Alice <alice@example.test>\nX-Tag: Value\n\nBody: plain text', 'folded'],
  ['draft.mbox', 'From nobody Tue Sep 15\nX-Header: one <a@b>\n  and <c@d>\n\nX-Header: body\nSubject: Re: Notes', 'a@b'],
  ['build.spec', 'Name: demo\nRequires(foo): bar\n%ifarch x86_64\n%if 1 >= 0\n%prep\n%autosetup -p1\n%attr(0755,root,root) %{name}\n%endif # 注释🧪', 'autosetup'],
  ['defs.SPEC', '%description\n例子\n%install\nmkdir -p \u0024{RPM_BUILD_ROOT}\n%{?defined thing} $PACKAGED\n%files', 'RPM_BUILD_ROOT'],
  ['plot.m', 'In[1] := 16^^ff + .23\u0060\u00603*^+2\nf[x_Integer] := #3 &\n(* outer (* 内层🧪 *) end *)\nGlobal\u0060value::usage = "说明"', 'x_Integer'],
  ['cells.nb', 'Notebook[{Cell["one"],\n  Cell[BoxData["中文"]]}]\nOut[12] = {#name, ##2, \\[Gamma]}', 'BoxData'],
  ['package.wl', 'System\u0060foo::message: "abc"\nx: {a, _Integer}\nliteral = "跨行\n  值"', 'message'],
  ['script.WLS', '#!/bin/wolframscript\nMap[f, {1*^-3, 2.5\u0060, 3^^.12}]\n(* 注释🧪 *)', 'Map'],
  ['code.z80', 'start:\n  LD a, 0ffh\n  JR NZ, start\n  LD (hl), $ff\n  .db %101, "中文🧪"\n; end', 'NZ'],
  ['rom.Z80', '#include "rom.inc"\n  ini\n  LD iyh, 1\n  ret pe\n  ld a, \'x\'\n  b_call foo', 'iyh'],
  ['module.d', '@safe unittest {\n  int delta = 0x10 + 1.2f;\n  /+ 外层🧪\n     注释 +/ if (delta != 0) assert(true);\n}', 'delta'],
  ['raw.D', 'struct Thing {\n  string raw = \u0060literal\\\n  内容\u0060;\n  wchar ch = \'中\'; // tail\n  /* abc */ pragma(msg, raw);\n}', 'pragma'],
  ['plant.mo', 'package Demo\n  model Plant\n    Real x(start=0.5e-2);\n  equation\n    der(x) := sin(time) .^ 2;\n  end Plant;\nend Demo;', '0.5e-2'],
  ['names.MO', "connector '端口🧪'\n  String message = \"跨行\n  名称\"; /* ignored\n      end */\nend '端口🧪';", '名称'],
  ['input.swift', '@available(macOS, *)\nfunc measure(_ data: Array<Int>) -> String {\n  /* 外层 /* 内层🧪 */ 还有 */\n  let result = data.first ?? -0x1.2p-3\n  return "值：\\(result + (2))"\n}', 'data.first'],
  ['notes.SWIFT', '#if DEBUG\nlet \u0060class\u0060 = """\n  第一行\\(String(describing: "\\(label)"))\n  第二行🧪\n  """\n#else\nlet item = array.map { $0.value }\n#endif', 'label'],
  ['labels.pyx', '@cython.cfunc\ncpdef make(self):\n  cdef int value = 0x20L\n  return f"{{前项🧪}} {self.values[0]:02} {1_2.3e-4j}"', 'self.values'],
  ['headers.PXD', 'cdef extern from "m.h" nogil:\n  ctypedef struct point:\n    double coords[2]\n  int measure(point *p)\n', 'point:'],
  ['included.pxi', 'DEF VERSION = 2\nIF VERSION:\n  name = rf"""两行\n{ {"x": f"{2 + 3}"} }\n"""\nELSE:\n  raise RuntimeError("值")', 'f"{2'],
  ['program.scm', '(define (calculate x)\n  #;(+ 1 #x20)\n  (let ([v #e#b101/11])\n    (list v 3.2e-2 #xA+Bi #i2@-3 \'(data 🧪) #T)))', 'calculate'],
  ['quoted.SS', ';; 标题\n(λ (x)\n  |escaped\\| symbol|\n  #|跨行\n    说明|#\n  "中文\\\"🧪\n   值" #;discard x)', 'discard'],
  ['limit.sieve', 'require ["fileinto"];\nif allof (size :over 5M, not true) {\n  fileinto "收件箱🧪";\n} else { stop; }', ':over'],
  ['reply.SIV', '/* rule\n  note */\nif true {\n  vacation text: # 标题\n当前离线🧪\n..literal\n.\n;\n}', '当前'],
  ['formatter.factor', 'USING: kernel math sequences ;\nIN: display\n: format ( value -- text )\n  12 0x2a 1.5 user"值🧪" ;', 'format ('],
  ['strings.FACTOR', 'M: number render ( x -- text )\nSTRING: greeting\n跨行🧪\n;\n"""raw\n  text"""\n#! trailing', 'render'],
  ['library.xq', 'xquery version "3.1";\nfor $entry in fn:doc("示例.xml")/child::entry\nwhere $entry/@size ge 2.0E+3\nreturn <p data-id="{$entry}">{xs:integer($entry)}</p>', 'child::'],
  ['module.XQM', 'module namespace app = "urn:example";\ndeclare function app:tag($label as xs:string) {\n  <tag role="primary">值🧪 {$label}</tag>\n};', 'app:tag'],
  ['names.xquery', "let $\"urn:example\":v := 'uri':token()\nreturn [🧪(), attribute code {$v}, 1.2E-3]", 'token'],
  ['markup.xqy', '<data flag>\n<!-- first\n终点 -->\n<![CDATA[文本🧪]]>\n<?xml version="1.0"?>\n{(: outer (: inner :) :)\n  text {"值"}}\n</data>', 'CDATA'],
  ['query.xy', 'element article {<node a="before\n继续" />, attribute name {"中文🧪"}}', 'attribute'],
  ['runner.ttcn', 'module Example {\n  type record Payload { bitstring bits, integer code }\n  testcase run() { setverdict(pass); activate(waiting()); }\n}', 'bitstring'],
  ['runtime.TTCN3', 'private function decode() return octetstring {\n  /* sample\n     说明🧪 */\n  @try { return \'0101\'B; } @catch { setverdict(fail); }\n}', '@catch'],
  ['params.ttcnpp', '#define MODE 1\nmodule Params {\n  const charstring label := "中文\n  🧪";\n  var integer value := %moduleId;\n}', 'moduleId'],
  ['runner.CFG', '[LOGGING]\nLogFile := "运行日志🧪"\nConsoleMask := ERROR_UNQUALIFIED | TTCN_WARNING\n[EXTERNAL_COMMANDS]\nBeginTestCase := "bootstrap.sh" # init', 'ERROR_UNQUALIFIED'],
  ['project.tcl', 'proc label {name} {\n    set data("标题🧪") $::app::name\n    elseif (2.5 > 1) { puts "结果" }\n}\n#* 跨行说明\n  完成 *#\nsource scripts/build.tcl', '$::app::name'],
  ['metadata.TCL', '# [ [ hidden script\n  user input 🧪 ] ] #\nnamespace eval demo {\n  set value $data("one\\\"two\n  three"); puts $value\n}\n# ordinary comment', 'three'],
  ['Main.hx', 'package demo;\n@:keep class Main {\n  public function render(arg:String):Void {\n    var count = arg.length;\n    if (count > 0) { var local = {name: arg}; trace(local.name); }\n    this.output = count;\n  }\n}', 'local.name'],
  ['Query.HX', '#if debug\nimport lib.Name;\nclass Query {\n  function run(item:Int) {\n    var rx = ~/^[a-z]+\\//gi;\n    switch (item) {\n      case 1: return field.🧪name;\n      default: return 1.0e-2;\n    }\n  }\n}\n#end', 'rx ='],
  ['message.dart', '@meta.immutable\nclass Message {\n  final String value;\n  String label(Item item) => "值 🧪 $value \u0024{item.label()}";\n  /* outer /* nested */ end */\n}', 'item.label'],
  ['strings.DART', "var raw = r'''开始 $name\n  内容🧪''';\nvar text = '''inline \u0024{run(\"value $name\")}\n text''';\nvar count = 1_024 + 0xFF_AA + .25;", 'value $name'],
  ['render.scala', '@main\nobject Render {\n  def paint(value: String) = value match {\n    case "start" =>\n      println("""中文🧪\ntext""")\n    case _ => \'fallback\n  }\n}', 'println'],
  ['nested.SCALA', "class Example {\n/* one /* two 🧪 */ three */\nval value = '\\n'\nval sym = 'known\nval text = \"跨行\n说明\"\n}", 'known'],
  ['plugin.nut', '#define BUILD \\\nVALUE 2 /* note */\nclass Slot {\n  function set(value) {\n    local enabled = true;\n    return value + 1.5;\n  }\n}', 'enabled'],
  ['parser.NUT', 'int\n  parse(root) {\n    foreach (k, v in root) { clone v; }\n  }\nlocal index_t index;\nfunction next(x) { return x; }', 'index_t'],
  ['entry.mm', '@interface Bridge : NSObject\n@property (nonatomic, strong) NSString *label;\n@end\n@implementation Bridge\n- (id)render { return @"中文🧪"; }\n@end\nnamespace demo { int read(); }', 'Bridge'],
  ['raw.MM', "#include \"widget.h\"\nWidget::Widget() { count = 12'345; }\nint* selected;\nauto msg = u8R\"item(中文🧪\n  next line)item\";\nBOOL ready = YES;", 'next line'],
  ['extensions.conf', '[incoming]\nexten => _X.,1,NoOp(\u0024{CALLERID(num)})\nsame => n,Playback("中文🧪")\ninclude => elsewhere\n#include routes.conf', 'Playback'],
  ['EXTENSIONS.CONF', ';-- block note\n甲🧪 --; [outgoing]\n;--- single line\nexten bad-assignment\n#exec command\nsame => n,Gosub(prepare,start,1)', 'Gosub'],
  ['hello.cob', '000100 IDENTIFICATION DIVISION.\n000200 PROGRAM-ID. DEMO.\n000300* 注释🧪\n000400     DISPLAY "Hello 中文".\n000500     STOP RUN.', 'DISPLAY'],
  ['data.CPY', '\t01  PARAMS.\n       05  COUNTER PIC 9(5) VALUE +100.\n       05  LABEL PIC X(10) VALUE "跨行\n      -  "说明🧪".\n' + ' '.repeat(71) + '🧪TAG123', 'TAG123'],
  ['log.ecl', '#OPTION("trace", 1);\nEXPORT Run := FUNCTION\n  dataset := DATASET([{1, "中文🧪"}], { INTEGER4 id; STRING12 label });\n  RETURN SORT(dataset, id);\nEND;', 'INTEGER4'],
  ['remote.ECL', 'IF(Ready, record: {\n  value := "a\\\nlong string";\n  /* inner note\n   中文 */\n  OUTPUT(value);\n})', 'string'],
  ['node.e', 'class ITEM_NODE\nfeature\n    label: STRING\n    do\n        Result := "中文 %\" literal"\n        value := 0b101 + 0c17 + 3.24\n    end -- 🧪', 'ITEM_NODE'],
  ['label.E', "class LABEL\n    long := \"跨行\n  内容🧪\"\n    valid? := True\n    Result := 'x%''\nend", '内容'],
  ['Main.elm', 'module Main exposing (main)\nmain = let\n    nested = {- 外层 {- inner -} -} Just 0x2a\n  in view nested\nshader = [glsl| vec4 shade = vec4(1.0); |]', 'Just'],
  ['Notes.ELM', 'label = """First\n    跨行🧪\n"""\ncharacter = \'a\'\nvalues = [1, 0.5e-2]\n\tmore = 0xabc', '跨行'],
  ['routine.mps', 'START(x) set total=+14.2E-3,place=$piece(x,"text",1)\nMAIN\tset:total>1 ^LABEL=@value\n   . write $length(place) ; 中文🧪', '$piece'],
  ['args.MPS', 'BEGIN%tag(arg) DO ^WORK\n  k result\n  quit:result\'=4 $QS(data,1)\n  ^🧪 ; tail', '$QS'],
  ['score.pig', 'raw = LOAD \'rows.txt\' AS (name:chararray, value:double);\npoints = FOREACH raw GENERATE group.$0, SUM(raw.value);\n/* 中文🧪\n   finish */ DUMP points;', 'chararray'],
  ['parse.PIG', 'result = FILTER input BY .5 < 4.7f AND (value >= 7);\n-- text\nDEFINE Convert "unresolved\\\ncontinued";\nDUMP result;', 'continued'],
  ['trades.q', 'trade:([] sym:\u0060a\u0060b;time:08:20 10:30:20)\nselect price from trade where sym=\u0060a / 中文🧪\nlogged:2024.09.15D01:25:30.110\n\\l utilities.q', '\u0060a\u0060b'],
  ['notes.Q', '/\n  block 中文🧪\n\\\nvalue:.25 0x12ff 0W 5j 10p\ndesc "across\nrows" 91invalid', '91invalid'],
  ['counter.st', 'Counter >> next\n[ | temp | temp := self value.\n  "中文🧪" temp := temp + 1. ^#label ]\nself new; read: $<escape>', 'temp :='],
  ['message.ST', '[ :value |\n   self print: #\'multi\nline\'; show: \'说明🧪\'.\n   ^ $🧪\n]', 'line'],
  ['content.vtl', '#foreach($item in $list)\n  #set($title = "中文🧪 $item.name")\n  $foreach.count $!bodyContent\n#end\n#* note *#\n#[[ $raw ]]#', 'item.name'],
  ['custom.VTL', '#@show($doc.read("prefix $value").title)\n#IF($flag) wrong case\n#{if}($ready)\n  # [ [ raw 🧪\n  ]]  #\n#{end}', 'title'],
  ['series.ys', 'Defun(f, {x}) [\n  10 # Rule(f, x_pattern) True x+1.2e-3;\n  // 注释🧪\n  f(4);\n];', 'x_pattern'],
  ['math.YS', '未知🧪 2 # Transform (_x) f(x);\nFromString("正文") [\n  /* outer\n  content */\n  g (.25);\n];', 'Transform'],
  ['sample.erl', '-module(sample).\n-spec take(binary(), integer()) -> tuple().\ntake(Value, Count) when is_binary(Value) ->\n    case Count of\n        0 -> #result{body = <<Value/binary>>};\n        _ -> erlang:put(?MODULE, "中文🧪")\n    end.', 'is_binary'],
  ['records.ERL', "-record(item, {name, count}).\nroute(R) ->\n  R#item.name,\n  'route test'/3,\n  foreign:is_atom(true),\n  [$\\x{41}, $🧪, 16#ff, 1.25e-3].\n% 中文", 'item.name'],
  ['layout.jl', 'function Shapes.paint(values::Vector{Tuple{Int,String}})\n    #= 外层 #= nested =# end =#\n    @inline render(:marker, values[end:2])\n    data = [sin(v) for v in values]\n    return raw"""前🧪\n跨行""" * string(0x.2p-1im)\nend', 'Tuple'],
  ['render.JL', "immutable Point\n    α::Float64\nend\ntext = \u0060echo 中文🧪\u0060\nc = '🧪'\ncode = '\\u03b1'\na = B' isa Vector\nb = .25 + 1_000.2f-3", 'Float64'],
  ['script.pl', "my $name = qq{前🧪};\nmy $text = <<'PAYLOAD';\n中文🧪 $name\nPAYLOAD\n$text =~ s/old/new/g;\nmy @items = qw{first second};\nprint $ENV{PATH}, $1, $^X;", 'PAYLOAD\n'],
  ['module.PM', 'package Demo::Order;\nmy $sample = <<CODE;\nvalue = qw(one two)\nCODE\n=item summary\n说明🧪\n=cut\nsub adjust { $_[0] =~ qr/alpha+/i; return q(result) }\n__DATA__\n中文🧪', 'qr/alpha'],
  ['model.dyl', 'define class <point> (<object>)\n  slot x :: <number>, init-keyword: x:;\n  slot y = #xFA;\nend class;\ndefine method paint (*canvas*, $brush) => ()\n  format-out("中文🧪");\nend;', 'init-keyword'],
  ['library.DYLAN', 'define library sample\n  use common-dylan;\n  export sample;\nend library;\n// literal forms\nlet names = #[#"item", #b1010, #o17, 1.25d-3];\nvalue :+1', '1.25d'],
  ['interface.intr', 'define interface\n  define C-function call-js\n    C-name: "example";\n    /* comment /* nested */ end */\n    result value :: <C-int>;\n  end;\nend interface;', '<C-int>'],
  ['account.oz', "local Counter in\n  class Counter\n    attr total:0\n    meth add(N)\n      total := @total + N\n    end\n  end\n  fun {Show X} if X == nil then '中文🧪' else ~0x20 end end\nend", 'Show'],
  ['route.OZ', "functor\nimport\n  System\nexport\n  Run\nprepare\n  proc {\u0060do work\u0060 X}\n    case X of nil then {System.showInfo \"空🧪\"}\n    [] _ then skip end\n  end\nend", 'do work'],
  ['startup.mrc', 'alias welcome {\n  if (%count >= 2) echo -a $chan $mynick(ready;still)\n  ; ordinary comment 中文🧪\n  ;(( raw text %name\n    ))  ; echo finished\n  var %text = $UPPER(message)\n}', '$UPPER'],
  ['network.MRC', 'on *:TEXT:*:#:{\n  /msg $chan $nick\n  /* 跨行🧪\n    end */\n  /echo \\\\x 0.25 / %event\n  Kick $chan $nick\n}', 'Kick'],
  ['image.pro', 'PRO view_image, path\n  data = READ_PNG(path)\n  IF N_ELEMENTS(data) GT 0 THEN BEGIN\n    PRINT, "中文🧪, ""image""", -1.25d-3\n  ENDIF\nEND ; done', '-1.25'],
  ['array.PRO', "FUNCTION make_array_tag, α\n  values = [0x1A, +42, .25D+4]\n  QUERY_CSV, 'it''s ready'\n  RETURN, query__(α)\nEND", "it''s"],
  ['site.pp', 'class demo::web {\n  include demo::basic\n  package { "curl": ensure => present, }\n  @@user { "deploy": comment => "中文🧪 $user", }\n  $data = find($facts)\n}', 'demo::web'],
  ['tune.PP', '# manifest\nNode["main"] -> File["path"]\nif $facts =~ /[c]entos/ {\n  mycustom::thing { "配置 \u0024{facts::arch}":\n    count => 12,\n  }\n}', 'facts::arch'],
  ["render.coffee","class Panel\n  constructor: (@title) ->\n  render: (item) => \"#{@title}: #{item.name}\"\n  list = (x for x in [1..10] when x > 3)\n  ### 中文🧪\n  body ###","item.name"],
  ["regex.COFFEE","define = (data) -> ///\n  ^foo ( [a-z]+ ) # pattern\n///gi\nsentence = \"\"\"中文🧪\n  next #{data}\n\"\"\"","[a-z]"],
  ["items.cr","@[AlwaysInline]\nstruct Item(T)\n  def get(value : T) : String\n    text = %Q{中文🧪 #{value}}\n    \"#{text.upcase}\"\n  end\nend","get"],
  ["iterator.CR","{% for type in [Int32, String] %}\n  class Box(T)\n    VALUE = 0x2a_i64\n    RX = /item\\d+/i\n  end\n{% end %}\nquery = <<-TEXT\n中文🧪\nTEXT","0x2a"],
  ["utility.ls","square = (n) -> n * n\nitems |> map (.value) |> filter (> 0)\ntext = \"中文🧪 #{square 2}\"\nregexp = // ^value (\\d+) //g\nexport square","square 2"],
  ["routes.LS","class Panel extends Base\n  main: (name) !->\n    labels = <[ one two three ]>\n    unless name is void\n      [label, count] = [name, 4]\n      label\n/* comments */","labels"],
  ["report.sas","%macro summary(data);\n  DATA work.report;\n    set &data;\n    if count >= 2 then label = \"中文🧪\";\n  RUN;\n%mend;\n%summary(work.source)","%summary"],
  ["sample.SAS","data input;\n  input id value;\n  datalines;\n1 2\n3 4\n;\nrun;\nproc print data=input;\n  var id value;\nrun;","datalines"],
  ['unicode.sas', 'DATA\n🧪 [{\nformat name.\nRUN;', '🧪'],
  ["theme.gss","@def PRIMARY_COLOR #036;\n@defmixin card(WIDTH) {\n  width: WIDTH;\n  grid-template-columns: repeat(2, 1fr);\n}\n.notice:hover { @mixin card(4em); color: PRIMARY_COLOR; }","@mixin"],
  ["conditional.GSS","@if (FEATURE) {\n @media screen and (min-width: 40em) {\n  .hint[role=\"note\"]::before { content: \"中文🧪\"; }\n }\n} @else {\n .hint { display: none; }\n}","::before"],
  ["report.textile","h2. 中文🧪 Report\n\nA *bold* and _italic_ paragraph with @code@.\n\n* first\n* second \"link\":https://example.test\n\n|_. Name |_. Value |\n| Total | 42 |","italic"],
  ["sample.TEXTILE","bq. A citation\n\nbc.. const word = \"中文\";\nsecond line\n\np. back to text with !image.png(alt)!\n\nfn1. Footnote","image.png"],
  ['guide.textile', 'h3. A *bold _nested_* paragraph\n\nbq.. First part\n\nSecond part [1]\n\np. Done.\n|_.(wide). Field | Value |\n[guide]https://example.test', 'nested'],
  ['footnote.textile', 'fn1. Source note\n[17] second reference\n\np. Body', 'second reference'],
  ["theme.styl","primary = #164e63\nrounded(radius = 4px)\n  border-radius radius\n.notice\n  color primary\n  &:hover\n    color lighten(primary, 10%)\n  content \"中文🧪\"","lighten"],
  ["layout.STYL","@media (min-width: 48rem)\n  .layout\n    display grid\n    &:before\n      content \"🎯\"\n  @supports (gap: 1rem)\n    .layout\n      gap 1rem","@supports"],
  ['aliases.styl', 'round(n)\n  border-radius n\n\n@keyframes appear\n  from\n    opacity 0\n  to\n    opacity 1\n\n.badge\n  &:hover\n    color red\n  @extend .label', 'opacity 1'],
  ["panel.pug","doctype html\nhtml(lang=\"zh\")\n  head\n    title= title\n  body\n    if items.length\n      each item in items\n        div.row(data-id=item.id) #{item.name}\n    script.\n      const enabled = true;","item.name"],
  ["page.JADE","mixin row(item)\n  a(href=item.url)&attributes({rel: \"external\"})= item.label\n//- 中文🧪\n+row(item)\n:markdown\n  # Heading\n  [title](https://example.test)\n","item.label"],
  ['branches.pug', 'extends layout.pug\nblock append content\n  include:markdown overview.md\n  case item.kind\n    when "choice": strong= item.name\n    default: em 未知🧪\n  each value, index in values\n    div.data(id=index class={active: value.ready})= value.title', 'active:'],
  ['attributes.PUG', 'img(\n  src="/image.svg"\n  alt=picture?.title\n  loading="lazy"\n  width=640\n  hidden\n)\n+row(item, {title: "中文🧪"})\n+#{selector}(item)\nol&attributes({class: theme})', 'loading'],
  ['embedded.jade', '- const {section, state: selected} = options;\n- function render({title}) { const prefix = "内容🧪"; return prefix + title; }\np= [{title: "alpha"}].map(({title}) => title.toUpperCase()).join(",")\nspan!= /item[0-9]+/i.test(name)\nspan=\u0060Last: \u0024{render(record)}\u0060', 'prefix + title'],
  ['incomplete.pug', 'div(\n  title="未结束🧪"\n  data-arg={state: item?.\n    nested\n)\n//- trailing comment\np hello\n', 'item?.'],
  ['control.pug', '- import {panel as layout} from "widgets";\n- const choose = (item) => item.name ?? option;\n- class Build { static create({key}) { return this.make(key); } }\n- for (const [key, value] of pairs) { if (key) use(value); }\np= typeof layout?.meta', 'make(key)'],
  ['async-attributes.pug', 'div(action=async (word) => await render(word) label="中文🧪")', 'render'],
  ['nginx.conf', 'worker_processes auto;\nhttp {\n  upstream app {\n    server 127.0.0.1:8080;\n  }\n  server {\n    listen 0.0.0.0:8443 ssl;\n    location / {\n      proxy_set_header Host $host;\n      proxy_pass http://app;\n    }\n  }\n}', 'proxy_set_header'],
  ['NGINX-LOCAL.CONF', '# 中文🧪\nserver {\n  set $message "第一行\\\n第二行";\n  listen [::]:80;\n  return 302 $redirect;\n}', '第二行'],
  ['nginx/sites/site.conf', 'location ~ ^/assets/ {\n  root /srv/site;\n  try_files $uri $uri/ =404;\n  # names\n}', 'uri/'],
  ['site-nginx.conf', '@media screen { selector { color: "青🧪"; } }\nhttp {\n  first🧪suffix\n  /* note\n     block end */\n  <!tail\n  test -->\n}', 'suffix'],
  ["view.vb","Imports System\nPublic Class Widget\n    Private ReadOnly Name As String\n    Public Function Render(value As Integer) As String\n        Return $\"中文🧪 {value:X}\"\n    End Function\nEnd Class","Render"],
  ["patterns.VB","<Obsolete(\"old\")>\nModule Demo\n    Sub Main()\n        Dim V = &H2A\n        If V > 2 Then\n            Console.WriteLine(\"Hello \"\"world\"\"\")\n        End If\n    End Sub\nEnd Module","&H2A"],
  ["check.vbs","Option Explicit\nDim value\nvalue = 17\nIf IsNumeric(value) Then\n    MsgBox \"中文🧪\" & value\nElse\n    WScript.Echo \"off\"\nEnd If","MsgBox"],
  ["script.VBS","Class C\n    Public Function Label(v)\n        Rem 中文🧪\n        Label = \"v=\" & CStr(v)\n    End Function\nEnd Class\nFor Each Item In Array(1, 2)\n    WScript.Echo Item\nNext","CStr"],
];

function viewFor(doc, language, anchor = 0, tabWidth = 4) {
  let state = EditorState.create({
    doc,
    selection: { anchor },
    extensions: [language, EditorState.tabSize.of(tabWidth)],
  });
  const view = {
    get state() { return state; },
    dispatch(tr) { state = tr.state ?? state.update(tr).state; },
    textDirectionAt() { return Direction.LTR; },
  };
  if (!forceParsing(view, doc.length, 1000)) throw new Error('Incomplete syntax tree');
  return view;
}

function sequence(view, start, command, parent) {
  view.dispatch({ selection: { anchor: start } });
  const result = [];
  let previous = parent ? String([start, start]) : String(start);
  while (command(view)) {
    const { anchor, head } = view.state.selection.main;
    const value = parent ? [anchor, head] : head;
    if (String(value) === previous) break;
    previous = String(value);
    result.push(value);
  }
  return result;
}

function navigation(view, file, doc, start) {
  return {
    file, doc, start,
    parents: sequence(view, start, commands.selectParentSyntax, true),
    left: sequence(view, start, commands.cursorSyntaxLeft, false),
    right: sequence(view, start, commands.cursorSyntaxRight, false),
  };
}

const fixtures = [];
const audit = process.argv.includes('--audit');
const documents = [];
for (const [file, doc, marker] of samples) {
  const language = await loadLanguageFor(file);
  if (!language) throw new Error(file + ' has no desktop language');
  const view = viewFor(doc, language);
  const start = doc.indexOf(marker) + 1;
  if (!start) throw new Error('Missing marker ' + marker + ' in ' + file);
  fixtures.push(navigation(view, file, doc, start));
  documents.push({ file, doc });
}

const plans = {
  enter: [
    ['a.cl', '(let ((x 1))§)'],
    ['a.el', '(defun f (x)§\n(done x))'],
    ['a.lisp', '(list "(inside§ end)" x)'],
    ['a.lisp', '(foo #| ( ) § comment|#\nbar)'],
    ['a.rq', 'WHERE {§}'],
    ['a.sparql', 'WHERE { ?x :p "text" ;§\n:p 4 . }'],
    ['a.ttl', '{ x:p [§ ] . }'],
    ['a.ttl', '@prefix ex: <urn:test> .\n  {\n    ex:s ex:p "跨行§引文"\n  }'],
    ['a.dtd', '<!DOCTYPE doc [§\n<!ELEMENT doc (#PCDATA)>\n]>'],
    ['a.dtd', '<!ATTLIST book§\n    id ID #REQUIRED\n>'],
    ['a.HS', '  value = 4§'],
    ['a.tex', '   \\documentclass{report}§'],
    ['a.z80', '  LD a, 20h§'],
    ['a.wl', '    Module[{x},§ x]'],
    ['a.d', 'void main() {§}'],
    ['a.d', 'foo(one,§\ntwo);'],
    ['a.d', '  /+ comment§continues +/'],
    ['a.mo', 'package Test\n  model Model§\nend Model;'],
    ['a.mo', '  String x = "前§后";'],
    ['a.swift', 'func render() {§}'],
    ['a.swift', 'let text = call(first: 1,§\nsecond: 2)'],
    ['a.swift', '    call( /* Note */§\ninput)'],
    ['a.pyx', 'cdef class Options:§\n  pass'],
    ['a.pyx', 'def f(a,\n      b):\n  return (a,§ b)'],
    ['a.pyx', '    name = """前§后"""'],
    ['a.pyx', '  value = f"{f(§2)}"'],
    ['a.scm', '(define (run items)§\n(map show items))'],
    ['a.scm', '(list datum§\nvalue)'],
    ['a.ss', '   (call [§])'],
    ['a.sieve', 'if true {§}'],
    ['a.siv', 'if allof (true,§\nfalse) { stop; }'],
    ['a.sieve', '  text: # header\n值🧪§\n.\n;'],
    ['example.ttcn', '  module Test {§}'],
    ['example.cfg', '  [LOGGING]§\nLogFile := "new"'],
    ['example.factor', '  : render ( input -- output )§'],
    ['example.xq', '  return {§}'],
    ['example.tcl', '  if {$flag} {§}'],
    ['a.hx', 'class Main {\n    function f(a:Int) {§}\n}'],
    ['a.hx', 'function value() {\n  var x =§\n  1;\n}'],
    ['a.hx', 'switch (item) {\n  case 1:§\n    return item;\n}'],
    ['a.hx', 'var text = "前§后";'],
    ['a.dart', 'class Item {§}'],
    ['a.dart', 'void f() {\n  final text = "内容§🧪";\n}'],
    ['a.scala', 'val result = xs.map { value =>§\n  value * 2\n}'],
    ['a.scala', 'object Demo {§}'],
    ['a.nut', 'function run(a,§\nb) { return a; }'],
    ['a.nut', '  int§\nvalue'],
    ['a.mm', '@interface Demo : NSObject§\n@end'],
    ['a.mm', 'namespace app {\nvoid run() {\n  if (ready) {§}\n}\n}'],
    ['a.cob', '000100     DISPLAY "中文🧪"§\n000200     STOP RUN.'],
    ['a.cpy', '      01 ITEM§'],
    ['a.ecl', 'EXPORT F := TRANSFORM ({§})'],
    ['a.ecl', 'choice := IF(input,§\nresult, other);'],
    ['a.q', '  values: [§]'],
    ['a.st', 'make := [§]'],
    ['a.st', '    [ self new.\n\n^self§\n]'],
    ['a.st', '[ self new.\n    value.\n§\n]'],
    ['a.ys', 'Defun(f, {}) [§]'],
    ['a.erl', 'route(X) when§\n  is_atom(X) -> X.'],
    ['a.erl', 'start() ->\n  case read() of§\n    item -> ok\n  end.'],
    ['a.jl', 'function paint(x)§\nshow(x)\nend'],
    ['a.jl', 'values = [§]'],
    ['a.oz', 'local Value in§\n  {Show Value}\nend'],
    ['a.oz', 'class View\n  meth init§\n  end\nend'],
    ['a.coffee', 'if ready§\n  submit()'],
    ['a.coffee', 'result = call(value,§\n  other)'],
    ['a.cr', 'class Item\n  def render§\n  end\nend'],
    ['a.cr', '{% for item in ITEMS %}§\n{% end %}'],
    ['a.ls', 'square = (x) ->§\n  x * x'],
    ['a.vb', 'Do While ready§\nLoop'],
    ['a.vbs', 'If ready Then§\nEnd If'],
    ['a.gss', '@component Panel {\n  .notice {§}\n}'],
    ['a.gss', '.banner {\n  background: url(§asset.svg);\n}'],
    ['a.styl', '@media (min-width: 48em)§\n  .notice'],
    ['a.styl', 'ul > li§\n  border 0'],
    ['nginx.conf', 'server {§\n}'],
    ['nginx/sites/site.conf', 'upstream item {\n  server localhost:80;§\n}'],
  ],
  indent: [
    ['a.cl', '(defun f (x &optional flag)\n(write x)\n (if flag\n   (write flag)\n0))'],
    ['a.el', '(list a\n      b\n#|comment (\n) |#\n  c)\n foo'],
    ['a.lisp', '\t(list x\n(y z) \n    (p q))'],
    ['a.rq', 'SELECT ?s WHERE {\n  ?s :p [\n:q "值" ;\n      :r ?s\n  ] .\n     OPTIONAL {\n ?s :p 0\n}\n }'],
    ['a.sparql', 'ASK { ?o :a ?b ;\n           :p 0 .\n FILTER(\n x = y\n )\n}'],
    ['a.ttl', '@prefix x: <urn:x> .\n{\n x:a x:p [\n  x:q "中文🧪"\n ] .\n}'],
    ['a.dtd', '<!DOCTYPE book [\n<!ELEMENT book (head, body)>\n <!ELEMENT head (#PCDATA)>\n<!ATTLIST body\nid ID #IMPLIED\n   >\n   ]>'],
    ['a.dtd', '<?xml version="1.0" ?>\n <!DOCTYPE doc [\n     <!ENTITY e "x">\n<!ELEMENT doc (item)>\n    ]>'],
    ['a.d', 'class Thing {\n@safe\nvoid f() {\nif (true)\n        run(1,\n2);\n}\n}'],
    ['a.mo', 'package Test\nmodel Sensor\nReal current;\n  equation\nder(current) = 1;\n   end Sensor;\nend Test;'],
    ['a.swift', 'func example(value: Int) {\nlet result = f(a: value,\n  b: 2)\n}\n  let x = [\n1,\n  2\n]'],
    ['a.pyx', 'cdef class Math:\ndef first(self):\ntry:\n  call(1,\n2)\nexcept ValueError:\nreturn 0\n\nelse:\n   pass'],
    ['a.ss', '(let ([name 1])\n (list name\n  #;(+ 2 3)\n"值"))'],
    ['a.scm', '\t(list x\n[aux (read)\n  value]\nlast)'],
    ['a.sieve', 'if allof (true,\nfalse) {\nstop;\n  } else {\n  discard;\n}'],
    ['a.hx', 'class Demo {\nfunction print(value:Int) {\nvar data = value,\nname = "值";\nswitch (data) {\n   case 1:\ntrace(name);\n default:\nreturn;\n }\n}\n}'],
    ['a.dart', 'class Demo {\nvoid render() {\nswitch (x) {\ncase 1:\nreturn;\ndefault:\ncall(1,\n2);\n}\n}\n}'],
    ['a.scala', 'val value = xs.map { a =>\n a + 1\n}\nclass Example {\n/* comment\nstuff */\nval r = Seq[Item](1,\n 2)\n}'],
    ['a.nut', 'class Demo {\nfunction walk(items) {\nforeach (x in items) {\nreturn x;\n}\n}\n}'],
    ['a.mm', 'namespace demo {\ntemplate <typename T>\nT build(T input) {\nswitch (input) {\ncase 1:\nreturn input;\ndefault:\nreturn 0;\n}\n}\n}'],
    ['a.cpy', '000001 WORKING-STORAGE SECTION.\n01 ITEM PIC X(4).\n   STOP RUN.'],
    ['a.ecl', '#OPTION("trace",1)\nIF (ready) {\ncall(content, x,\ny);\n/* note\n  more */\n}\nOUTPUT(result);'],
    ['a.q', 'p: {\nx+y\n  [z]\n}'],
    ['a.st', '[ :item |\nitem value.\n  [\n    self log.\n  ]\n\n^self\n]'],
    ['a.ys', 'Defun(f,{x})\n[\n2 # Rule(x_pattern) x;\n/* note\n  内容 */\nf(x);\n];'],
    ['a.erl', 'choose(Value) when\nis_binary(Value) ->\ncase Value of\n<<>> -> empty;\n_ -> Value\nend.'],
    ['a.jl', 'function run(values)\nfor v in values\nif v > 0\nprint(v)\nelse\ncontinue\nend\nend\nend'],
    ['a.oz', 'local Text in\nproc {Show}\nif Text == nil then\nskip\nelse\n{System.showInfo Text}\nend\nend\nend'],
    ['a.coffee', 'class Panel\nconstructor: (@title) ->\n  @title\nrender: (item) =>\n"item"\n'],
    ['a.cr', 'lib Link\nfun get_items( count : Int32 ) : Void\nend\nclass Demo\n def call\nrun(1,\n2\n   )\nend\nend'],
    ['a.ls', 'class Item\nrender: (label) ->\n label\ntext = "中文🧪"'],
    ['a.vb', 'Public Class Demo\nPublic Sub Render()\nIf ready Then\nGo()\nElse\nStop()\nEnd If\nEnd Sub\nEnd Class'],
    ['a.vbs', 'Class Item\nSub Render()\nDo While ready\nCall paint()\nLoop\nEnd Sub\nEnd Class'],
    ['a.gss', '@media screen and (min-width: 60em) {\n .banner {\ncolor: red;\n  &:hover { background: #abc; }\n}\n}\n@counter-style dots {\nsystem: cyclic;\n  symbols: "●";\n}'],
    ['a.styl', '.panel\ncolor red\n .menu\nfont-family Arial\n &:hover\n  color #abc\n@media (width: 20em)\n.column\n  display grid'],
    ['nginx.conf', 'http {\ninclude mime.types;\n server {\nlocation / {\ntry_files $uri =404;\n}\n }\n}'],
  ],
};
for (const [kind, cases] of Object.entries(plans)) {
  for (const entry of cases) {
    const [file, marked] = entry;
    const doc = marked.replace('§', '');
    const anchor = Math.max(0, marked.indexOf('§'));
    const view = viewFor(doc, await loadLanguageFor(file), anchor);
    if (kind === 'indent') view.dispatch({ selection: { anchor: 0, head: doc.length } });
    const command = kind === 'enter' ? commands.insertNewlineAndIndent : commands.indentSelection;
    if (!command(view)) throw new Error(kind + ' was unavailable for ' + file);
    const result = view.state.doc.toString();
    const head = view.state.selection.main.head;
    entry.push(kind === 'enter' ? result.slice(0, head) + '§' + result.slice(head) : result);
  }
}

if (audit) {
  let seed = 0x4d4f4445;
  const next = limit => {
    seed = (Math.imul(1664525, seed) + 1013904223) >>> 0;
    return (seed >>> 8) % limit;
  };
  const fragments = [
    'a', '#| note |#', '"unfinished', '🧪', '中文', '-', '\u2028', '\t', '+', '#',
    ' #\\(', '(#(', 'a:b', 'a.b:', '?标签', '$a.2', 'IF', '∘.', 'true', '.01e+2',
    "'a'B", 'a:foo%20b', 'read-only', ': test', '  ) ]', ' ', '}', '1/2', '\\|\\|',
    'DECLARE', '^', '[{', '.(', 'S"', ' /* /// * */ ', 'typedef', 'interface', 'ArrayBuffer',
    'COUNT', ' #\\🧪name', '😀node', 'null', ' / ',
  ];
  const existing = ['x.apl', 'x.asn1', 'x.bf', 'x.lisp', 'x.forth', 'x.rq', 'x.ttl', 'x.webidl'];
  const added = ['x.dtd', 'x.hs', 'x.tex', 'x.mbox', 'x.spec', 'x.wl', 'x.z80'];
  const sources = ['x.d', 'x.mo', 'x.swift', 'x.pyx'];
  const sourceFragments = [
    ...fragments, '/+ x', '+/', '*/', 'body', '@safe', '#if', 'class', 'for', '0x2p-1', '-0b1_1',
    'x.foo', '\u0060class\u0060', '$7', '(', ')', '(\tword', ':', '/* n /* m */', '"""', '\\(f(3))',
    '\\(', 'package', 'model', 'equation', 'initial algorithm', 'Real', '<=', '.^', "''", "'abc",
  ];
  const cythonFragments = [
    ...sourceFragments, 'cdef', 'cpdef', 'nogil', 'def', 'return', 'pass', 'lambda',
    'elif a:', 'finally:', 'f"{', 'fr"""', '}}', '}x"', '0b1_0L', '1.25j', 'self.value',
    '@boundscheck', 'None', '\\', '(((#', 'int_ä', 'int🧪',
  ];
  for (const file of [...existing, ...added, ...sources]) {
    const tokens = file === 'x.pyx' ? cythonFragments : sources.includes(file) ? sourceFragments : fragments;
    for (let i = 0; i < 28; i++) {
      const lines = Array.from({ length: 3 + next(4) }, () =>
        Array.from({ length: 2 + next(7) }, () => tokens[next(tokens.length)]).join(next(2) ? ' ' : ''));
      documents.push({ file, doc: lines.join('\n') });
    }
  }
  const tabbed = "if test:\n  if flag:\n    keep()\n\t 'a''b'\n  return label";
  for (const tabWidth of [2, 4, 8]) {
    documents.push({ file: 'tabs.pyx', doc: tabbed, tabWidth });
  }
  const newModes = [
    ['x.scm', [
      ...fragments, '#e#b1011', '#x#i+a+bi', '#o17/2', '#e3/4', '#d-3', '#d.23', '#tready',
      '#;atom', '#;)', '#;(append 1 2)', "'(", "'[", '|long\\|symbol|', 'define', 'λ', 'let*-values',
      '1##.##s-2', '9#', '+i', '#x1e+2i', '1/3e7', '1@-3', ']', '; tail',
    ]],
    ['x.siv', [
      ...fragments, 'text: # title', 'text:', '.', '..other', ':contains', 'if allof (', 'elsif',
      'stop;', '"edge\\', '9m', '5G', ') {', '}', ' #line', '/* start', '*/ done',
    ]],
    ['x.factor', [
      ...fragments.filter(ch => ch !== '\u2028'), '#! run', '! note', '"""', 'STRING: hidden', 'USING:',
      'IN: sequences', 'M: number print', ': f ( x -- y )', ':: f ( x -- )', 'GENERIC g ( x -- )',
      'HELP: name', 'foo*', '<word', 'V{', '0x,a', '0b0,1', '0o17', '-12', '1 2 ', '1,2 ', ';',
    ]],
    ['x.xquery', [
      'item', '🧪', '🧪(', '中文', 'element 🧪(', 'attribute', ' ', '\t', 'child::', ':=', '>',
      '<root>', '</root>', '<tag a="x"', '/>', '<a free />', '"open', "'", '(:', ':)', '(: left (: nested',
      ']]>', '<![CDATA[', '<!-- comment', '-->', '<?xml', '?>', 'xs:string', '$f', '$"urn":v',
      'fn:doc(', '1.25E-9', '2e3', '(', ')', '{', '}', '[', ']', '"ns":label', "'ns':label",
    ]],
    ['x.ttcn', [
      ...sourceFragments, '#define MODE 1', '%moduleId', 'bitstring', 'charstring', 'BEGIN', 'activate',
      'read', 'send', 'setverdict', 'pass', '@lazy', '@tryfall', '%🧪suffix', "'0101'B", '"path"H',
      'private', 'ifpresent', '1a.2', '\\:', '.?', '@%word', '<<=>',
    ]],
    ['x.cfg', [
      ...sourceFragments, '[LOGGING]', '.#', 'BeginTestCase', 'EndTestCase', 'Yes', 'FileMask',
      'ERROR_UNQUALIFIED', '-foo', 'TTCN_WARNING', ':=', '|||', "'fa'h", 'Appended', '0.26m',
    ]],
    ['x.tcl', [
      ...sourceFragments, '#* note', '*#', '# [ [ comment', ']]#', '] ] #', ']]   #', '$::name',
      '$data(', 'elseif', 'package', 'pacKage', 'namespace', 'PUTS', '"value"', '2.6', '}}',
    ]],
    ['x.hx', [
      ...sourceFragments, 'var', 'var 🧪name', 'field.🧪item', 'function f(', 'function New(',
      'switch (v)', 'case 1:', 'default:', 'while(', 'return', 'in', 'for(', 'this', 'extern',
      'static', 'import', 'typedef', 'Item<Int>', '0xA', '-1.25e+2', '1..2', '9.8.7',
      'a++', '@:keep', '#if demo', '~/[x]\\//gi', 'do {', '/* comment', '*/',
    ]],
    ['x.dart', [
      ...sourceFragments, '@meta.Tag', '"first $name', '"val \u0024{value}', "'x $Value '",
      "r'''$raw", "'''", 'String', 'int', 'Root', 'class', 'Foo_Bar', '#xx', '0xFF_00',
      '1_0.1e-8', 'var', 'switch', '\u0024{ nested }', '/* layer /* nested', '*/ closer',
    ]],
    ['x.scala', [
      ...sourceFragments, 'val x', 'def f', 'case', 'object', 'Int', 'Vector', "'short",
      "'\\n'", "'\\012'", "'🧪'", "' '", '"""', '=>', 'yield', 'null', '@ann', ':',
      '/* outer /* inner', '*/', '*/ split', '>>>', 'u8', '0xAAu',
    ]],
    ['x.nut', [
      ...sourceFragments, 'local', 'function f', 'int', 'size_t', 'char*', 'true', 'case',
      'return', 'foreach', '#include "file.nut"', '#define FOO \\', '>=', 'type[x]', '.25f',
      'a*', '  \\', '// hello', '/* open', '*/ close',
    ]],
    ['x.mm', [
      ...sourceFragments, '@interface', '@end', 'NSObject', 'BOOL', 'YES', '@autoreleasepool',
      'class Demo', 'template', 'namespace', 'Thing::Thing(', 'std::Type', 'Thing::~Thing(',
      "1'000", '-7LL', 'R"xy(text', ')xy"', 'u8"unicode"', 'LR"r(raw)r"', 'R""',
      '#define FOO \\', '#include "x.h"', 'ptrdiff_t*', 'id *', '__align', '_K', 'NS_ENUM',
    ]],
    ['extensions.conf', [
      ...fragments, ';-- open', '--; close', ';--- rest', '[bridge]', '#exec test', 'exten',
      'same', 'include', 'ignorepat', ' => ', '=>bad', ',1,', ',n,', 'NoOp', 'playback', '\u0024{a}', "'",
    ]],
    ['x.cob', [
      ...fragments, '000100', '      *', 'STOP RUN.', 'END-IF', '1.3e', '-0x10', '<<',
      '01 VAR PIC', 'LOW-VALUES', "''", '"', ' '.repeat(65), '\t\t', '12345🧪', ' '.repeat(71) + '🧪suffix',
    ]],
    ['x.ecl', [
      ...sourceFragments, '#option', 'IF', '// tail', 'record', 'STRING32', 'integer4_', 'FROM',
      'link', 'UNSIGNED', 'failmessage', 'deprecated', 'ERROR', '#option', 'ROW', ' Keep', 'null',
    ]],
    ['x.e', [
      ...fragments, 'class', 'True', 'Void', 'do', 'Result', 'with', 'STUFF_7', 'Mixed',
      '"a%"b', '0b11', '0c70', '0Xf', '12.5?', 'AND', 'and', 'is_open?', '+=', ':=', '>>>', '-- tail',
    ]],
    ['x.elm', [
      ...sourceFragments, '{-', '-}', '{- layer {- deeper', '0xFE', "'x\\''", "[glsl|{", '|]',
      '"a"', '"""', 'Uppercase', 'xYz', 'in', 'let', 'where', 'alias', 'exposing', '0e-2', '00014',
    ]],
    ['x.mps', [
      ...fragments, 'START', ' quit:result', '$QUERY', '$pi', '$Piece', '$a', '$X1', '%a3',
      ' +14.2E-3', '^VAR', '@input', '%__4', '. ', '  DO', 'WRITE', ' ', "'>=", '"first"',
    ]],
    ['x.pig', [
      ...sourceFragments, 'forEach', 'group.', 'group)', 'SUM', 'CHArARRAY', 'size', 'BAG',
      'PigStorage', '.25', ' |< ', '-- doc', '/* line', '*/ end', '"text\\', '  word. ',
    ]],
    ['x.q', [
      ...fragments, 'select', 'from', 'asc', '\u0060item/test', '\u0060 \u0060item', '2024.01m', '2012.03.16D12:34:15.1234',
      '23:56:24', '04:30', '2D12:22', '0N', '110b', '19j', '1p', '3.5e-2', '77oops', '\\', '/', '\\l', '{plot',
    ]],
    ['x.st', [
      ...sourceFragments, '| temp |', '^', 'nil', 'myself', 'true', 'false', '$<name>', '$🧪',
      '$\u0060', '#item', "#'text", 'self', 'thisContext', '[', ']', ' x+2', '->', ' ; a', '#🧪',
    ]],
    ['x.vtl', [
      ...fragments, '#set($item=', '#if(', '#if', '#IF(', '#@f(', '#else', '#end', '#{elseif}',
      '# [ [ raw', ']]#', ']] #', ']]]', '#* note', '*#', '## end', '$foreach.first',
      '$!bodyContent', '$node.fn().title', '\\$a', '"text $field', "'arg'",
    ]],
    ['x.ys', [
      ...sourceFragments, 'Defun(', 'Deriv ', 'f(x)', ' g (', 'x_pattern', "'''_name'", 'ForEach',
      'RulePattern', '42 #', '12.30E-2', '\\', '// tail', '/* start', '*/ close', '#_x', '];',
    ]],
    ['x.erl', [
      ...sourceFragments, '-spec ', '- module', '- opaque', 'case', 'begin', 'end', 'of', 'receive',
      'after', 'when', 'foo:', 'erlang:', 'is_atom(', '#item.', 'Foo', '?MODULE ', '$\\xAF', '$🧪',
      '$\\u', 'x/4', "'remote' / 1", '<<', '>>', '=:=', '=/=', '<-', '->', '||', 'Fun',
      'list_to_atom(', '123.5E-', '36#ZZ', '% tail', 'Évalue', 'ß@name',
    ]],
    ['x.jl', [
      ...sourceFragments, 'mutable', 'primitive', 'module', 'function', 'type', '[end:2',
      '::Vector{', '} >', 'isa', 'isa.(', 'in(', '@inline', '@>', ':thing', ':|=', '..', '....',
      "#= nest", "=# done", "0b1_0", "0x.1p+2im", "4._8", "1_2.3f+4", "2e_3", "0x1_",
      "2.5im", "'🧪'", "'\\uD800'", "'\\U0010ffff'", "''", "'''", "raw\"\"\"", "\u0060literal",
    ]],
    ['x.pl', [
      ...sourceFragments, 'my', 'local', '$ENV{PATH}', 'print', '$! ', '$^X', '$_', '$\\',
      "q(x)", "qq[", "qx'", "qw!", "qr/", "s{abc}", "tr/", "m/", "y<", "x =~ /",
      '<<END', "<<'MARK'", 'END', 'MARK', '=item heading', '=cut', '__END__', '__DATA__',
      '$12', '\u0024{1}', '\u0024{var::data}', '%INC', 'readline', 'STDOUT', 'FOO::bar', '10.2e+3',
    ]],
    ['x.dyl', [
      ...sourceFragments, 'C-function', 'define', 'end', 'begin', 'slot', 'with-double',
      'without-extra', '<interface>', '$number', '*status*', 'foo:', '#key', '#xF0', '#b101',
      '#o17', '#fake', '#[', '##', '::', '1.25d-2', '.0s+01', 'a10b', '==', 'cerror', '/* nest', '*/',
    ]],
    ['x.oz', [
      ...sourceFragments, 'class', 'meth', 'proc {', 'fun ', 'functor', 'if', 'end', '[ ]',
      '[]', 'do', 'try', 'export', 'then', 'nil', 'unit', 'Count', 'doWork', '\u0060do work\u0060',
      ':::', '\\=:', '0xFF', '~0Xab', '~42e~2', '~name', '% sample', '/* open', '*/',
    ]],
    ['x.mrc', [
      ...sourceFragments, 'alias', 'kick', 'Kick', 'msg', '/echo', '$chan', '$abs', '$alias:',
      '$mystuff(', '%item_1', '3.14e+2', ';((raw', ';( (maybe', '))   ;', ';end', ')));\t',
      '/* start', 'end */', '\\\\🧪', '\\\u2028', '0x17', '%(', 'if', 'and', 'foo:bar',
    ]],
    ['x.pro', [
      ...sourceFragments, 'read_png', 'QUERY_CSV', 'query_', 'QUeRY___', 'ENDFOR',
      'begin', 'END', 'else', 'if', 'PRINT', '-0x2a', '.5d+2', '10e-', '0Xff',
      '+2.5e-4', '"quoted""phrase"', "'A''B'", '"unfinished', '; comment', 'α', "new",
    ]],
    ['x.pp', [
      ...sourceFragments, 'class', 'include', 'ensure =>', 'resource {', '@@cron', 'file',
      'File["tmp"]', 'if', 'else', 'ClassName', 'Pro::Name', 'a(', 'a {', 'b =>',
      '"before $variable', '\u0024{facts::x}', '$bad:', 'a_file', '=>', '$1x', '$_', '/^line/',
    ]],
    ['x.coffee', [
      ...sourceFragments, 'else', 'when', 'return', 'debugger', '?.', '@name', '@1', 'then',
      '### doc', '###', "'''", '"""', "''", '/[a-z]/ig', '///', 'g///i', '1...2', 'x *=', '=>',
      'class @Window', 'f(', '(', ')', '  several', '   ', '0b0101', '0o117', '0x2a',
    ]],
    ['x.cr', [
      ...sourceFragments, 'def []?', 'struct Name', 'abstract def id', '@[AlwaysInline]', '@@last',
      'macro def iterate', '{% for N in Numbers %}', '{{ type.name }}', '#{label}', '%Q{message}',
      '%r[ab+c]', '%x_name', '% foo', '%q|中文🧪|', '<<-END', "<<-'MARK'", 'MARK',
      ':[]?', ':false', ':"literal #{raw}"', 'end', 'elsif', 'then', 'if!', 'begin', 'friend?',
      "'🧪'", '\\🧪next', '0.25', '1.25e-3', '0o02345_0', '1.2_e-3',
    ]],
    ['x.ls', [
      ...sourceFragments, 'class Thing', 'unless', 'next', 'then', 'switch', 'return', 'and',
      'instanceof', '!!', '&1', '--a', '->', '~>', '<[words ]>', '"""\n#captured', '"""',
      "'''literal'''", '"#{value}"', '#name', '/[x/]/g', '//  [ab] ', ' //gi', '///', '1_000ms',
      'Array', 'parseInt', 'undefined', 'new', 'prototype', 'obj .method',
    ]],
    ['x.sas', [
      ...sourceFragments, 'proc print', 'data work.output;', 'DATA', 'retain', 'run;',
      '%macro sample;', '%mend', '%let', '%name(x)', '&param.', '&&prev', 'datalines;',
      '  cards;', 'p=42.5', '0..1', 'Keep', '"a""b"', "'x''y'", '/* comment', '*/ run;',
      'quit;', 'var', 'then', 'floor', 'library.a', 'include', 'retain item', '&中文',
    ]],
    ['x.vb', [
      ...sourceFragments, 'End Sub', 'Sub', 'Namespace Demo', 'rem note', "' comment",
      'ElseIf ready Then', 'Do While', 'Loop', 'For Each', 'Next', 'True', 'Nothing',
      'System.String', 'cuInt', '42US', '23.5D', '&HFFUL', '&O701', '0x1', '"a""b"', '"a"C',
      "''' Xml", '_', 'Then work()', '/=', '^=', 'Dim thing As Integer',
    ]],
    ['x.vbs', [
      ...sourceFragments, 'On Error Resume Next', 'Property Get name', 'End Property', 'Get',
      'If ready Then', 'ElseIf ready Then doIt()', 'Do While', 'Select Case', 'Next', 'Nothing',
      'empty', 'Err.Number', 'MyArray', 'formatnumber(', 'Dim item', 'Rem rest', 'Rem\ttext',
      "' note", '17e-3', '0.9', '42L', '0xAB', '"with""quote"', 'ByVal arg', 'False',
    ]],
    ['x.gss', [
      ...sourceFragments, '@component Badge {', '@scope(.hint)', '@def KEY #123;', '@mixin',
      '@media (min-width: 2rem)', '@font-face', '@keyframes pulse', '@counter-style levels',
      '.badge:hover', '.hint[role="note"]', 'color: red', 'grid-template-columns: 2fr',
      '--fresh: 1', 'background: url(https://example.invalid/x)', 'calc(2px + 1em)',
      'prefix: url(unfinished', ')', 'menu:hover {', 'text-decoration', '! important', '#rgba',
      '1.2rem', '-.7em', 'outline', 'color: -webkit-red', 'src: url("中文🧪")', '%', 'article:',
    ]],
    ['x.textile', [
      ...fragments, 'h2. ', 'h4(center). 中文', 'p. ', 'bq.. Quote', 'notextile.. ',
      'bc. ', 'pre. ', '--', 'h1.. ', '||', '|_. Name |_. Value |', '| (grid). X |',
      '*(class#id) _italic_', '## Intro', '*** Nested', 'fn1. Ref', '(c)', '[17]',
      '*bold*', '**word**', '??cite??', '@code@', '__emphasis__', '==no *raw*==',
      '+yes+', '-removed-', '~sub~', '^sup^', '%span%', '!img.png(alt)!:link',
      '"page":/path', '[link]/path', '- Label:= Description', '=:',
      '<div>你好</div>', '<b id="x">body</b>', '<div><br></div>', '<<', '""',
      '(table)(wide)', '{width:10%}', '[fr]', ' \t', '\u2029',
    ]],
    ['x.styl', [
      ...sourceFragments, '@font-face', '@charset', '@extend .label', '@keyframes pulse',
      '@media (min-width: 43em)', '@supports (gap: 1rem)', 'padding-top 4rem', 'primary = red',
      'menu:hover', '.badge', '&__item', '/.root', 'u[data-name="x"]', '["thing"]', '$thing.prop',
      '\tcolor @border-color', '{style}', 'value[', '}', 'url-prefix(example)', 'url(thing.svg)',
      'font-family Arial', '-webkit-appearance: none', 'lighten(color, 10%)', 'trunc(-.5px)',
      '65%', '1.25rem', '!optional', 'if not', '+space(4)', 'not-allowed', 'i = 7', 'for i in',
      'if ready', 'from', 'to', '// end', '/* nested', '*/ outside', '\u2028 .other',
    ]],
    ['nginx-extra.conf', [
      ...sourceFragments, 'server {', 'http', 'map', 'proxy_pass', 'proxy_set_header', 'listen 8080;',
      'map_hash_bucket_size', 'return 301', 'try_files $uri', '$server_name', 'ssl on;', 'include',
      'first🧪suffix', '🧪name', "中文🧪", '@media', '<!-- comment', '-->', '>=', '~=', '|=',
      'server_name app.invalid', '/srv/x', '127.0.0.1:5678', "'next\\", 'tail"', 'variable: value',
      'location /', 'error_page 404 /not_found.html;', ';;', 'no_such_directive', '\u2028', '\u2029',
    ]],
  ];
  for (const [file, tokens] of newModes) {
    for (let i = 0; i < 40; i++) {
      const lines = Array.from({ length: 3 + next(4) }, () =>
        Array.from({ length: 2 + next(7) }, () => tokens[next(tokens.length)]).join(next(2) ? ' ' : ''));
      documents.push({ file, doc: lines.join('\n') });
    }
  }
  for (const tabWidth of [2, 4, 8]) {
    documents.push({ file: 'fixed.cob', tabWidth, doc: '\t01 MAIN PIC X(2).\n12345🧪* tail\n' + ' '.repeat(71) + '🧪TAG123\n000102* 中文🧪' });
    documents.push({ file: 'aligned.coffee', tabWidth, doc: 'class Item\n\tdraw: (value) ->\n   emit(value,\n\t    "中文🧪")\n\t  finish()' });
    documents.push({ file: 'aligned.ls', tabWidth, doc: 'class Item\n\tdraw: (value) ->\n   emit(value,\n\t       "中文🧪")\n\t finish()' });
    documents.push({ file: 'aligned.styl', tabWidth, doc: '@media (min-width: 20em)\n\t.card\n\t padding 4px\n   color #abcd\n\t .title\n   height 2rem' });
  }
  const pugExpressions = [
    'label', 'record?.title', '"中文🧪"', 'true', '0x2a', 'data[0]', 'call(item, index)',
    'items.find(x => x.enabled)', '{"selected": ready, 1: value}', '/item[0-9]+/gi.test(name)',
    '[...rows, item]', 'ok ? left.title : right.title', 'section || "default"', 'typeof detail',
    'function render({title}) { return title; }', '\u0060value=\u0024{item.title}\u0060',
    'new Map([[0, "零"]])', '(() => ({...theme, value: 3}))()', 'await render(index)',
    'value++ + 12_000', '[choice, 3.8e+2, 5_000n]', 'object?.["text"]', 'class extends Base {}',
    'async (msg) => await add(msg)', 'render(\u0060text\u0024{v ? \u0060inner\u0024{v}\u0060 : "empty"}\u0060)',
  ];
  const pugStatements = [
    '- let selected, count = 0;',
    '- const entry = ({title, ...rest}) => render(title, rest);',
    '- function render(title) { const valid = title.length; return valid ? title : "空"; }',
    '- try { invoke(); } catch (error) { trace(error); }',
    '- for (const {id} of items) { items[id]++; }',
    '- class Page extends Base { static init() { return this.create(); } get name() { return this.label; } }',
    '- import * as resources from "lang";',
    '- export {value as selected};',
  ];
  for (let i = 0; i < 80; i++) {
    const a = pugExpressions[next(pugExpressions.length)];
    const b = pugExpressions[next(pugExpressions.length)];
    const c = pugExpressions[next(pugExpressions.length)];
    const script = i % 4 === 0 ? pugStatements[next(pugStatements.length)] + '\n' : '';
    const end = i % 2 ? '\n  //- 中文🧪' : '\n  | extra text';
    documents.push({
      file: i % 2 ? 'mixed.pug' : 'mixed.jade',
      doc: script + 'section.card(data-info=' + a + ' title=' + b + ')\n'
        + '  if ready\n    span= ' + c + '\n  else\n    +empty("中文")' + end,
    });
  }
  const extensions = process.argv.find(arg => arg.startsWith('--extensions='))?.split('=')[1].split(',');
  const cases = extensions
    ? documents.filter(({ file }) => extensions.includes(file.split('.').at(-1).toLowerCase()))
    : process.argv.includes('--new-modes')
    ? documents.filter(({ file }) => /\.(?:dtd|hs|tex|ltx|text|mbox|spec|m|nb|wl|wls|z80)$/i.test(file))
    : process.argv.includes('--source-modes')
      ? documents.filter(({ file }) => /\.(?:d|mo|swift|pyx|pxd|pxi)$/i.test(file))
      : documents;
  const audited = [];
  for (const { file, doc, tabWidth = 4 } of cases) {
    const view = viewFor(doc, await loadLanguageFor(file), 0, tabWidth);
    const tokens = [];
    syntaxTree(view.state).iterate({ enter(node) {
      if (node.name && !node.type.isTop) tokens.push([node.from, node.to, node.name]);
    } });
    const cursors = [];
    for (let start = 0; start <= doc.length;) {
      const { parents, left, right } = navigation(view, file, doc, start);
      cursors.push({ start, parents, left, right });
      start += doc.codePointAt(start) > 0xffff ? 2 : 1;
    }
    const indent = [];
    if (/nginx.*\.conf$/i.test(file) || /\.(?:cl|el|lisp|rq|sparql|ttl|dtd|d|mo|swift|pyx|pxd|pxi|scm|ss|sieve|siv|hx|dart|scala|nut|mm|cob|cpy|ecl|q|st|ys|erl|jl|oz|coffee|cr|ls|vb|vbs|gss|styl)$/i.test(file)) {
      for (let row = 1; row <= view.state.doc.lines; row++) {
        indent.push(getIndentation(view.state, view.state.doc.line(row).from));
      }
    }
    audited.push({ file, doc, tabWidth, tokens, cursors, indent });
  }
  process.stdout.write(JSON.stringify(audited) + '\n');
} else {
  const emit = (cases, indent) => cases.map(c => ' '.repeat(indent) + JSON.stringify(c)).join(',\n');
  process.stdout.write('{\n  "navigation": [\n' + emit(fixtures, 4)
    + '\n  ],\n  "indentation": {\n    "enter": [\n' + emit(plans.enter, 6)
    + '\n    ],\n    "indent": [\n' + emit(plans.indent, 6) + '\n    ]\n  }\n}\n');
}
