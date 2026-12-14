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

/// The page script for one search: `query` (empty clears), `step` 1 or -1 to move from the current
/// match, 0 to search afresh from the first match in view. Answers "active/total".
pub fn search_script(query: &str, step: i32) -> String {
    let q = serde_json::to_string(query).unwrap_or_else(|_| "\"\"".into());
    format!("{FIND_JS}({q},{step})")
}

/// Searches the text the page shows (not scripts, styles or hidden elements) across elements, case
/// left out; marks every match with the CSS Custom Highlight API and scrolls the current one into
/// view. Kept per document in ebrowser's content world.
const FIND_JS: &str = r#"((q,step)=>{
const S=window.__ebrowserFind||(window.__ebrowserFind={q:'',ranges:[],i:-1});
const H=(window.CSS&&CSS.highlights)?CSS.highlights:null;
if(H&&!S.sheet){try{S.sheet=new CSSStyleSheet();S.sheet.replaceSync('::highlight(ebrowser-find){background-color:#ffff00;color:#000}::highlight(ebrowser-find-current){background-color:#ff9632;color:#000}');document.adoptedStyleSheets=[...document.adoptedStyleSheets,S.sheet]}catch(e){}}
const clear=()=>{if(H){H.delete('ebrowser-find');H.delete('ebrowser-find-current')}};
if(!q){S.q='';S.ranges=[];S.i=-1;clear();return '0/0'}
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
const fresh=step===0||S.q!==q;
let i;
if(!ranges.length)i=-1;
else if(fresh){i=0;const sel=getSelection();let from=null;
if(sel&&sel.rangeCount&&sel.isCollapsed){const c=sel.getRangeAt(0),rs=c.getClientRects();
if(rs.length&&rs[0].top>=0&&rs[0].top<innerHeight)from=c}
for(let k=0;k<ranges.length;k++){
if(from){if(ranges[k].compareBoundaryPoints(Range.START_TO_START,from)>=0){i=k;break}}
else{const r=ranges[k].getBoundingClientRect();if(r.top>=0){i=k;break}}}}
else{i=((S.i<0?(step>0?-1:0):S.i)+step+ranges.length)%ranges.length}
S.q=q;S.ranges=ranges;S.i=i;
clear();
if(H&&ranges.length){H.set('ebrowser-find',new Highlight(...ranges));H.set('ebrowser-find-current',new Highlight(ranges[i]))}
if(i>=0){const r=ranges[i].getBoundingClientRect();
if(r.top<0||r.bottom>innerHeight||r.left<0||r.right>innerWidth){
const el=ranges[i].startContainer.parentElement;if(el)el.scrollIntoView({block:'center',inline:'nearest'})}}
return (i+1)+'/'+ranges.length})"#;

/// The script that ends a search: the marks go.
pub fn clear_script() -> String {
    search_script("", 0)
}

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
    fn the_script_carries_the_words_as_a_json_string() {
        let s = search_script("a\"b</script>", 1);
        assert!(s.ends_with(r#"("a\"b</script>",1)"#));
        assert!(clear_script().ends_with(r#"("",0)"#));
    }
}
