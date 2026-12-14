//! Find in page (⌘F, ⌘G, ⇧⌘G, ⌘E) after Cra's FindCommand, FindBarPlacement, FindBarButtons and
//! FindAfterLoad. Cra asks Chromium for the count and the highlights; WebKit's own find gives
//! neither, so ebrowser searches the page's text with a script in its own content world: every
//! match marked as Chrome marks them (yellow, the current one orange) and the bar showing "2/14".

use crate::Id;

/// Edit ▸ Find's commands, by Cra's ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindCommand {
    /// Find… (⌘F): the bar opens or takes the keys again; with text selected on the page, searching it.
    Show,
    /// Find Next (⌘G) and Find Previous (⇧⌘G).
    Step { forward: bool },
    /// Use Selection for Find (⌘E).
    UseSelection,
}

/// What the window does for a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindEffect {
    /// Show the bar, its last search all selected, with the keys.
    ShowBar,
    /// Search the bar's text again, to the next or previous match.
    Search { forward: bool },
    /// Read the page's selection, then show the bar searching it.
    SearchSelection,
}

impl FindCommand {
    pub fn from_action(action: &str) -> Option<FindCommand> {
        match action {
            "find" => Some(FindCommand::Show),
            "findNext" => Some(FindCommand::Step { forward: true }),
            "findPrevious" => Some(FindCommand::Step { forward: false }),
            "useSelectionForFind" => Some(FindCommand::UseSelection),
            _ => None,
        }
    }

    /// ⌘F reads the page's selection first, unless the bar's field has the keys: then it selects
    /// what's typed there. ⌘G opening a closed bar keeps the last search, as Chrome's does.
    pub fn shows_bar_with_selection(self, bar_has_keys: bool) -> bool {
        self == FindCommand::Show && !bar_has_keys
    }

    /// ⌘G with no bar opens it, as Chrome's and Arc's do, rather than search for text no one sees.
    pub fn effect(self, bar_shown: bool) -> FindEffect {
        match self {
            FindCommand::Show => FindEffect::ShowBar,
            FindCommand::Step { forward } if bar_shown => FindEffect::Search { forward },
            FindCommand::Step { .. } => FindEffect::ShowBar,
            FindCommand::UseSelection => FindEffect::SearchSelection,
        }
    }
}

/// Longer selections don't go in the bar, as in Chrome.
pub const MAXIMUM_SELECTION_LENGTH: usize = 250;

/// The search ⌘F opens with for the page's selected text: its first line, trimmed. None when
/// that leaves nothing or the selection is longer than the maximum (in UTF-16, as the page counts).
pub fn query_from_selection(selection: &str) -> Option<String> {
    let text = selection.trim();
    if text.encode_utf16().count() > MAXIMUM_SELECTION_LENGTH {
        return None;
    }
    let line = text.lines().next().unwrap_or("").trim();
    (!line.is_empty()).then(|| line.to_string())
}

/// What ⌘F runs on the page: its selected text. One it will search is collapsed to its start as
/// it is read, so the search starts at the selected word and makes it the current match.
pub const SELECTION_SCRIPT: &str = "(()=>{const s=getSelection();if(!s)return '';const t=s.toString(),q=t.trim();if(q&&q.length<=250&&s.rangeCount)s.collapseToStart();return t})()";

/// The bar: 300 × 38 pt, 10 pt in from the page's top trailing corner (Cra's CraMetrics).
pub const BAR_WIDTH: f64 = 300.0;
pub const BAR_HEIGHT: f64 = 38.0;
pub const BAR_INSET: f64 = 10.0;
/// Its ✕, ▼ and ▲: 26 pt squares, 3 pt in from the trailing edge (Arc 1.176.1).
pub const BUTTON_SIDE: f64 = 26.0;
/// The hover square's corners and fill, white or black by the bar's appearance (Cra's
/// FindBarButtons: Arc's dark bar shows white at 10 %).
pub const HOVER_RADIUS: f64 = 6.0;
pub fn hover_fill(dark: bool) -> (f64, f64) {
    if dark { (1.0, 0.10) } else { (0.0, 0.06) }
}
pub const BUTTON_TRAILING_INSET: f64 = 3.0;

/// The bar's frame in a top-down (flipped) space where the page is at `x, y, width` (Cra's
/// FindBarPlacement): its top trailing corner, `BAR_INSET` from both edges, never left of the page.
pub fn bar_origin(page_x: f64, page_y: f64, page_width: f64) -> (f64, f64) {
    ((page_x + page_width - BAR_WIDTH - BAR_INSET).max(page_x), page_y + BAR_INSET)
}

/// The count beside the field: "active/total", "0/0" with no match, nothing without words.
pub fn count_label(query: &str, active: usize, total: usize) -> String {
    if query.is_empty() {
        return String::new();
    }
    format!("{}/{}", if total == 0 { 0 } else { active }, total)
}

/// A load in the bar's tab ended its search; once that page has loaded, the bar searches it again
/// for the same words (Cra's FindAfterLoad). One search per load.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FindAfterLoad {
    stopped_in: Option<Id>,
}

impl FindAfterLoad {
    pub fn load_stopped(&mut self, tab: Id) {
        self.stopped_in = Some(tab);
    }
    /// A search started since: its results stand.
    pub fn searched(&mut self) {
        self.stopped_in = None;
    }
    /// True once for the load that ended the bar's search in `tab`.
    pub fn load_ended(&mut self, tab: Id) -> bool {
        if self.stopped_in != Some(tab) {
            return false;
        }
        self.stopped_in = None;
        true
    }
}

/// The script that counts `query` in one frame (an empty query clears it): every match marked,
/// none current. Answers "total/from", `from` the match a fresh search starts at in that frame
/// (the first at or after a caret in view, else the first in view, else 0; -1 with none).
pub fn count_script(query: &str) -> String {
    let q = serde_json::to_string(query).unwrap_or_else(|_| "\"\"".into());
    format!("{FIND_JS}({q},'count',-1)")
}

/// The script that makes match `index` of a frame's last count the current one (orange) and
/// scrolls it into view; -1 leaves that frame with none current.
pub fn show_script(index: Option<usize>) -> String {
    let k = index.map_or(-1, |i| i as i64);
    format!("{FIND_JS}('','show',{k})")
}

/// The script that ends a search: the marks go.
pub fn clear_script() -> String {
    count_script("")
}

/// In the page's top frame: the iframe showing `url` scrolled into view, when it is out of it, so
/// a match inside it can be seen.
pub fn frame_into_view_script(url: &str) -> String {
    let u = serde_json::to_string(url).unwrap_or_else(|_| "\"\"".into());
    format!(
        "(u=>{{for(const f of document.querySelectorAll('iframe,frame')){{if(f.src!==u)continue;const r=f.getBoundingClientRect();\
if(r.bottom<0||r.top>innerHeight||r.right<0||r.left>innerWidth)f.scrollIntoView({{block:'center',inline:'nearest'}});return 'ok'}}return 'none'}})({u})"
    )
}

/// One frame's answer to `count_script`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameCount {
    pub total: usize,
    pub from: Option<usize>,
}

/// "3/1" back as a frame's count; -1 for `from` gives none.
pub fn parse_frame_count(answer: &str) -> Option<FrameCount> {
    let (a, b) = answer.split_once('/')?;
    let total = a.trim().parse().ok()?;
    let from: i64 = b.trim().parse().ok()?;
    Some(FrameCount { total, from: usize::try_from(from).ok().filter(|f| *f < total) })
}

/// The current match after a search over the page's frames, in order (the top frame first, then
/// its frames as they reported): numbered one after another as Chrome numbers them. `previous` is
/// the current (frame, match) of the last search with the same words; a fresh search (`step` 0,
/// or new words) starts in the first frame with matches, where its `from` says. Gives
/// (frame, match in it, active from 1, total), or None with no match anywhere.
pub fn pick(frames: &[FrameCount], previous: Option<(usize, usize)>, step: i32) -> Option<(usize, usize, usize, usize)> {
    let total: usize = frames.iter().map(|f| f.total).sum();
    if total == 0 {
        return None;
    }
    let offset = |f: usize| frames[..f].iter().map(|c| c.total).sum::<usize>();
    let global = match previous.filter(|_| step != 0) {
        Some((f, local)) if f < frames.len() => {
            let at = (offset(f) + local.min(frames[f].total.saturating_sub(1))).min(total - 1);
            (at as i64 + step as i64).rem_euclid(total as i64) as usize
        }
        Some(_) => if step > 0 { 0 } else { total - 1 },
        None => {
            let f = frames.iter().position(|c| c.total > 0)?;
            offset(f) + frames[f].from.unwrap_or(0)
        }
    };
    let mut rest = global;
    for (f, c) in frames.iter().enumerate() {
        if rest < c.total {
            return Some((f, rest, global + 1, total));
        }
        rest -= c.total;
    }
    None
}

/// Searches the text a frame shows (not scripts, styles or hidden elements) across elements, case
/// left out, and marks every match with the CSS Custom Highlight API; "show" makes one current
/// and scrolls it into view: centred with its element when that fits the view, else the match
/// itself centred (text straight in a tall element would leave it out of sight). WebKit paints no
/// mark on text that sits straight in `<body>`. Kept per document in ebrowser's content world.
const FIND_JS: &str = r#"((q,mode,k)=>{
const S=window.__ebrowserFind||(window.__ebrowserFind={q:'',ranges:[],i:-1});
const H=(window.CSS&&CSS.highlights)?CSS.highlights:null;
const css='::highlight(ebrowser-find){background-color:#ffff00;color:#000}::highlight(ebrowser-find-current){background-color:#ff9632;color:#000}';
if(H&&!S.sheet){try{S.sheet=new CSSStyleSheet();S.sheet.replaceSync(css);document.adoptedStyleSheets=[...document.adoptedStyleSheets,S.sheet]}catch(e){}}
const clear=()=>{if(H){H.delete('ebrowser-find');H.delete('ebrowser-find-current')}};
const mark=()=>{clear();if(H&&S.ranges.length){H.set('ebrowser-find',new Highlight(...S.ranges));if(S.i>=0&&S.ranges[S.i])H.set('ebrowser-find-current',new Highlight(S.ranges[S.i]))}};
if(mode==='show'){S.i=(k>=0&&k<S.ranges.length)?k:-1;mark();
if(S.i>=0){const g=S.ranges[S.i],out=r=>r.top<0||r.bottom>innerHeight||r.left<0||r.right>innerWidth;
if(out(g.getBoundingClientRect())){const el=g.startContainer.parentElement;
if(el&&el.getBoundingClientRect().height<=innerHeight)el.scrollIntoView({block:'center',inline:'nearest'});
else{if(el)el.scrollIntoView({block:'nearest',inline:'nearest'});const r=g.getBoundingClientRect();
if(r.top<0||r.bottom>innerHeight)scrollBy(0,r.top+r.height/2-innerHeight/2);
if(r.left<0||r.right>innerWidth)scrollBy(r.left+r.width/2-innerWidth/2,0)}}}
return 'ok'}
if(!q){S.q='';S.ranges=[];S.i=-1;clear();return '0/-1'}
const skip=new Set(['SCRIPT','STYLE','NOSCRIPT','TEMPLATE','HEAD','TITLE','IFRAME','OBJECT','SVG']);
const seen=new Map();
const shows=el=>{if(seen.has(el))return seen.get(el);let v=true;
for(let e=el;e&&e.nodeType===1;e=e.parentElement){if(skip.has(e.tagName.toUpperCase())){v=false;break}}
if(v&&el.checkVisibility)v=el.checkVisibility({visibilityProperty:true,opacityProperty:false});
seen.set(el,v);return v};
const nodes=[],starts=[];let text='';
const w=document.createTreeWalker(document.body||document.documentElement,NodeFilter.SHOW_TEXT);
for(let n=w.nextNode();n;n=w.nextNode()){if(!n.data||!n.parentElement||!shows(n.parentElement))continue;
nodes.push(n);starts.push(text.length);let t='';for(const c of n.data){const l=c.toLowerCase();t+=(l.length===c.length)?l:c}text+=t}
const needle=(()=>{let t='';for(const c of q){const l=c.toLowerCase();t+=(l.length===c.length)?l:c}return t})();
const at=o=>{let lo=0,hi=starts.length-1;while(lo<hi){const m=(lo+hi+1)>>1;if(starts[m]<=o)lo=m;else hi=m-1}return lo};
const ranges=[];
for(let o=text.indexOf(needle);o>=0&&ranges.length<1000;o=text.indexOf(needle,o+needle.length)){
const a=at(o),b=at(o+needle.length-1);const r=document.createRange();
try{r.setStart(nodes[a],o-starts[a]);r.setEnd(nodes[b],o+needle.length-starts[b]);ranges.push(r)}catch(e){}}
let from=-1;
if(ranges.length){from=0;const sel=getSelection();let c=null;
if(sel&&sel.rangeCount&&sel.isCollapsed){const s=sel.getRangeAt(0),rs=s.getClientRects();
if(rs.length&&rs[0].top>=0&&rs[0].top<innerHeight)c=s}
for(let j=0;j<ranges.length;j++){
if(c){if(ranges[j].compareBoundaryPoints(Range.START_TO_START,c)>=0){from=j;break}}
else{const r=ranges[j].getBoundingClientRect();if(r.top>=0){from=j;break}}}}
S.q=q;S.ranges=ranges;S.i=-1;mark();
return ranges.length+'/'+from})"#;

/// "2/14" back as (2, 14).
pub fn parse_count(answer: &str) -> Option<(usize, usize)> {
    let (a, b) = answer.split_once('/')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_by_cra_ids_and_what_they_do() {
        assert_eq!(FindCommand::from_action("findPrevious"), Some(FindCommand::Step { forward: false }));
        assert_eq!(FindCommand::from_action("reload"), None);
        assert_eq!(FindCommand::Step { forward: true }.effect(false), FindEffect::ShowBar);
        assert_eq!(FindCommand::Step { forward: true }.effect(true), FindEffect::Search { forward: true });
        assert_eq!(FindCommand::UseSelection.effect(false), FindEffect::SearchSelection);
        assert!(FindCommand::Show.shows_bar_with_selection(false));
        assert!(!FindCommand::Show.shows_bar_with_selection(true));
        assert!(!FindCommand::Step { forward: true }.shows_bar_with_selection(false));
    }

    #[test]
    fn a_selection_gives_its_first_line_and_long_ones_none() {
        assert_eq!(query_from_selection("  word \n second").as_deref(), Some("word"));
        assert_eq!(query_from_selection("   "), None);
        assert_eq!(query_from_selection(&"a".repeat(251)), None);
        assert_eq!(query_from_selection(&"a".repeat(250)).map(|s| s.len()), Some(250));
    }

    #[test]
    fn the_bar_sits_in_the_pages_top_trailing_corner_and_counts_as_chrome() {
        assert_eq!(bar_origin(100.0, 50.0, 800.0), (590.0, 60.0));
        assert_eq!(bar_origin(100.0, 50.0, 200.0), (100.0, 60.0));
        assert_eq!(count_label("", 0, 0), "");
        assert_eq!(count_label("x", 3, 0), "0/0");
        assert_eq!(count_label("x", 2, 14), "2/14");
        assert_eq!(parse_count("2/14"), Some((2, 14)));
        assert_eq!(parse_count("nope"), None);
    }

    #[test]
    fn a_load_searches_again_once() {
        let t = Id::new();
        let mut f = FindAfterLoad::default();
        assert!(!f.load_ended(t));
        f.load_stopped(t);
        assert!(f.load_ended(t));
        assert!(!f.load_ended(t));
        f.load_stopped(t);
        f.searched();
        assert!(!f.load_ended(t));
    }

    #[test]
    fn the_scripts_carry_the_words_as_json_strings() {
        let s = count_script("a\"b</script>");
        assert!(s.ends_with(r#"("a\"b</script>",'count',-1)"#));
        assert!(clear_script().ends_with(r#"("",'count',-1)"#));
        assert!(show_script(Some(3)).ends_with("('','show',3)"));
        assert!(show_script(None).ends_with("('','show',-1)"));
        assert!(frame_into_view_script("https://x/\"y").ends_with(r#"("https://x/\"y")"#));
    }

    #[test]
    fn a_frames_count_reads_back() {
        assert_eq!(parse_frame_count("3/1"), Some(FrameCount { total: 3, from: Some(1) }));
        assert_eq!(parse_frame_count("0/-1"), Some(FrameCount { total: 0, from: None }));
        assert_eq!(parse_frame_count("2/5"), Some(FrameCount { total: 2, from: None }));
        assert_eq!(parse_frame_count("x"), None);
    }

    #[test]
    fn matches_are_numbered_across_frames_in_order() {
        let c = |total, from| FrameCount { total, from };
        // The top frame has 2, a frame 0, another frame 3.
        let frames = [c(2, Some(1)), c(0, None), c(3, Some(0))];
        // Fresh: where the first frame with matches starts.
        assert_eq!(pick(&frames, None, 0), Some((0, 1, 2, 5)));
        // Next from the top frame's last goes into the third frame; past the end wraps.
        assert_eq!(pick(&frames, Some((0, 1)), 1), Some((2, 0, 3, 5)));
        assert_eq!(pick(&frames, Some((2, 2)), 1), Some((0, 0, 1, 5)));
        assert_eq!(pick(&frames, Some((0, 0)), -1), Some((2, 2, 5, 5)));
        // A fresh search ignores where the last one was.
        assert_eq!(pick(&frames, Some((2, 2)), 0), Some((0, 1, 2, 5)));
        // Only a frame has matches: a fresh search starts there.
        assert_eq!(pick(&[c(0, None), c(4, Some(2))], None, 0), Some((1, 2, 3, 4)));
        // A frame gone since: start over in the step's direction.
        assert_eq!(pick(&[c(2, Some(0))], Some((5, 0)), 1), Some((0, 0, 1, 2)));
        assert_eq!(pick(&[c(2, Some(0))], Some((5, 0)), -1), Some((0, 1, 2, 2)));
        // Fewer matches than before in the same frame.
        assert_eq!(pick(&[c(2, Some(0))], Some((0, 7)), 1), Some((0, 0, 1, 2)));
        assert_eq!(pick(&[c(0, None), c(0, None)], None, 1), None);
    }
}
