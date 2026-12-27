# The functions of jq that are written in its own language, with the same results as in jq 1.7.

def empty: {}[] as $x | .;
def error: error_empty as $x | .;
def error(message): (message | error_empty) as $x | .;

def true: 0 == 0;
def false: 0 != 0;
def null: [][0];
def not: if . then false else true end;
def select(f): if f then . else empty end;

def tostring: "\(.)";
def isnan: type == "number" and _is_nan;
def isinfinite: type == "number" and (. == infinite or . == -infinite);
def isfinite: type == "number" and (isinfinite | not);
def isnormal: type == "number" and ((. == 0 or isnan or isinfinite) | not);
def abs: if type == "number" and . < 0 then -. elif type == "number" then . else error("\(type) has no absolute value") end;
def toarray: if type == "array" then . else [.] end;

def values: select(. != null);
def nulls: select(. == null);
def booleans: select(type == "boolean");
def numbers: select(type == "number");
def finites: select(isfinite);
def normals: select(isnormal);
def strings: select(type == "string");
def arrays: select(type == "array");
def objects: select(type == "object");
def iterables: select(type == "array" or type == "object");
def scalars: select(type != "array" and type != "object");

def range($from; $to):
  if ($from | type) == "number" and ($to | type) == "number" then range($from; $to; 1)
  else error("range counts from one number to another one") end;
def range($to): range(0; $to);
def repeat(f): def again: ., (f | again); again;
def recurse(f): def again: ., (f | again); again;
def recurse: recurse(.[]?);
def recurse(f; condition): recurse(f | select(condition));
def while(condition; f): def again: if condition then ., (f | again) else empty end; again;
def until(condition; f): def again: if condition then . else f | again end; again;

def getpath($path): reduce $path[] as $key (.; .[$key]);
def setpath($path; $value): getpath($path) = $value;
def del(f): delpaths([path(f)]);
def paths: path(..) | select(length > 0);
def paths(f): path(.. | select(f)) | select(length > 0);
def leaf_paths: paths(scalars);
def pick(f): . as $all | reduce path(f) as $path (null; setpath($path; $all | getpath($path)));

def map(f): [.[] | f];
def map_values(f): .[] |= f;
def walk(f): def again: if type == "object" then map_values(again) elif type == "array" then map(again) else . end | f; again;
def add(f): reduce f as $x (null; . + $x);
def add: add(.[]);

def first: .[0];
def last: .[-1];
def nth($n): .[$n];
def nth($n; f): if $n < 0 then error("nth counts from 0") else first(skip($n; f)) end;
def isempty(f): first((f | false), true);
def all(f; condition): isempty(first(f | condition | select(not)));
def any(f; condition): isempty(first(f | condition | select(.))) | not;
def all(condition): all(.[]; condition);
def any(condition): any(.[]; condition);
def all: all(.);
def any: any(.);
def flatten($depth):
  if $depth < 0 then error("the depth of flatten starts at 0")
  else reduce .[] as $x ([]; if ($x | type) == "array" and $depth > 0 then . + ($x | flatten($depth - 1)) else . + [$x] end) end;
def flatten: flatten(1000000000);
def combinations: if length == 0 then [] else .[0][] as $x | (.[1:] | combinations) as $rest | [$x] + $rest end;
def combinations($n): . as $all | [range($n)] | map($all) | combinations;
def min_by(f): reduce min_by_or_empty(f) as $x (null; $x);
def max_by(f): reduce max_by_or_empty(f) as $x (null; $x);
def min: min_by(.);
def max: max_by(.);
def transpose: if . == [] then [] else . as $all | (map(length) | max) as $most | [range(0; $most) as $i | [$all[][$i]]] end;
def unique_by(f): [group_by(f)[] | .[0]];
def unique: unique_by(.);

def keys: keys_unsorted | sort;
def to_entries: [keys_unsorted[] as $key | {key: $key, value: .[$key]}];
def from_entries:
  reduce .[] as $x ({}; . + {
    ($x | if .key == null then .k // .name // .Name // .K // .Key else .key end | if type == "string" or . == null then . else tojson end):
    ($x | if has("value") then .value elif has("v") then .v else .Value end)
  });
def with_entries(f): to_entries | map(f) | from_entries;

def in(f): . as $x | f | has($x);
def inside(f): . as $x | f | contains($x);
def index($x): indices($x) | .[0];
def rindex($x): indices($x) | .[-1:][0];
def IN(f): any(f == .; .);
def IN(source; f): any(source == f; .);
def INDEX(source; f): reduce source as $x ({}; . + {($x | f | tostring): $x});
def INDEX(f): INDEX(.[]; f);

def ascii: [.] | implode;
def trimstr($x): ltrimstr($x) | rtrimstr($x);

def _flags($flags; $more):
  if $flags == null then $more
  elif ($flags | type) == "string" then $flags + $more
  else error("the flags of a pattern are a text such as \"g\"") end;
def match($re; $flags): _match($re; _flags($flags; ""))[];
def match($re): if $re | type == "array" then match($re[0]; $re[1]) else match($re; null) end;
def test($re; $flags): _match($re; _flags($flags; "")) | length > 0;
def test($re): if $re | type == "array" then test($re[0]; $re[1]) else test($re; null) end;
def _capture: [.captures[] | select(.name != null) | {(.name): .string}] | add // {};
def capture($re; $flags): match($re; $flags) | _capture;
def capture($re): match($re) | _capture;
def scan($re; $flags): match($re; _flags($flags; "g")) | if .captures | length > 0 then [.captures[].string] else .string end;
def scan($re): scan($re; null);
def split($between): . / $between;
def split($re; $flags): _split($re; _flags($flags; "g")) | map(strings);
def splits($re; $flags): split($re; $flags)[];
def splits($re): splits($re; null);
def sub($re; f; $flags): reduce _split($re; _flags($flags; ""))[] as $part (""; . + ($part | if type == "string" then . else _capture | f end));
def sub($re; f): sub($re; f; "");
def gsub($re; f; $flags): sub($re; f; _flags($flags; "g"));
def gsub($re; f): sub($re; f; "g");

def tostream: path(def again: (.[]? | again), .; again) as $path | getpath($path) | reduce path(.[]?) as $last ([$path, .]; [$path + $last]);
def fromstream(f): {value: null, ends: false} as $start
  | foreach f as $part ($start;
      if .ends then $start end
      | if $part | length == 2
        then setpath(["ends"]; $part[0] | length == 0) | setpath(["value"] + $part[0]; $part[1])
        else setpath(["ends"]; $part[0] | length == 1) end;
      if .ends then .value else empty end);
def truncate_stream(f): . as $depth | null | f | . as $part | if ($part[0] | length) > $depth then setpath([0]; $part[0][$depth:]) else empty end;

def todate: todateiso8601;
def fromdate: fromdateiso8601;

def @text: tostring;
def @json: tojson;
def @csv: format("csv");
def @tsv: format("tsv");
def @html: format("html");
def @uri: format("uri");
def @sh: format("sh");
def @base64: format("base64");
def @base64d: format("base64d");

def input_filename: $__file;
def env: $ENV;
