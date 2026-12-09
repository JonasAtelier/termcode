//! Syntax highlighting: syntect's states kept every `HL_CHECKPOINT` lines, a frame's time budget
//! (`FrameBudget`), and the far views' speculative passes.

use super::*;

/// Lines longer than this are not highlighted (minified code); state carries over unchanged.
const HL_MAX_LINE: usize = 4000;

/// A parser state is kept every this many lines: a state is 1.3-1.5 KB, one per line made
/// a 20k-line file cost ~28 MB. An edit re-parses from the checkpoint at or above it.
const HL_CHECKPOINT: usize = 32;

/// Lines above a far view that its speculative pass starts at, for some context.
const HL_SPEC_CONTEXT: usize = 20;

/// Highlighting time per frame, shared by everything one frame draws (text, minimap, peek).
pub const FRAME_BUDGET: Duration = Duration::from_millis(6);

thread_local! {
    /// Highlighting time per frame; None: unlimited (a test's reference frames).
    static BUDGET: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(Some(FRAME_BUDGET)) };
    /// When the current frame's highlighting stops; None outside a frame.
    static DEADLINE: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

fn out_of_time() -> bool {
    DEADLINE.with(|d| d.get().is_some_and(|t| Instant::now() >= t))
}

/// Starts a frame's highlighting budget (`ui::draw`); dropping it ends the frame. Outside
/// a frame highlighting has no budget, so every other caller gets complete results.
pub struct FrameBudget(());

impl FrameBudget {
    pub fn start() -> FrameBudget {
        DEADLINE.with(|d| d.set(BUDGET.with(|b| b.get()).map(|b| Instant::now() + b)));
        FrameBudget(())
    }
}

impl Drop for FrameBudget {
    fn drop(&mut self) {
        DEADLINE.with(|d| d.set(None));
    }
}

#[cfg(test)]
thread_local! {
    /// Speculative passes built (a test counts rebuilds).
    pub static SPEC_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub fn set_frame_budget(b: Option<Duration>) {
    BUDGET.with(|c| c.set(b));
}

pub(super) struct HighlightCache {
    syntax: &'static SyntaxReference,
    /// `states[c]` is the parser state at the start of line `c * HL_CHECKPOINT` (valid prefix).
    pub(super) states: Vec<(ParseState, HighlightState, semantic::Ctx)>,
    /// The state at the start of line `segs.len()` when that is not a checkpoint.
    front: Option<(ParseState, HighlightState, semantic::Ctx)>,
    /// Highlighted segments `(end byte, style)` per line (valid prefix).
    pub(super) segs: Vec<Vec<(usize, SStyle)>>,
    /// `theme::Syntax::gen` the cache was built with.
    gen: u64,
    /// The furthest line a view asked for: the sequential pass works toward it.
    want: usize,
    /// Segments of far views (each from its first line, `.0`), tokenised from a fresh state
    /// because the sequential pass is not there yet; shown until it is, then dropped. One
    /// region per view (editor groups, the peek), so views do not rebuild each other's.
    spec: Vec<(usize, Vec<Segs>)>,
    /// The last view was drawn before its lines were all exact (a later call this
    /// frame, the minimap's, may have finished them): draw it once more.
    /// ponytail: one flag per buffer, so an exact second view of it drawn later in the
    /// frame masks a stale first one (cosmetic, next event fixes it); per-frame id if seen.
    stale_view: bool,
}

/// One line's highlighted segments: `(end byte, style)`.
type Segs = Vec<(usize, SStyle)>;

/// One line's segments, advancing `st` (parse, highlight and semantic state) past it.
fn tokenise(line: &str, st: &mut (ParseState, HighlightState, semantic::Ctx), hl: &Highlighter, look: &theme::Syntax, lang: semantic::Lang) -> Segs {
    let plain = vec![(line.len(), PLAIN)];
    if line.len() > HL_MAX_LINE {
        return plain;
    }
    match st.0.parse_line(line, syntaxes()) {
        Ok(mut ops) => {
            semantic::alias_ops(&mut ops);
            let start = st.1.path.clone();
            let pieces = RangedHighlightIterator::new(&mut st.1, &ops, line, hl).map(|(s, _, r)| (r.end, s)).collect();
            semantic::refine(lang, line, &ops, start, pieces, &mut st.2, &look.sem)
        }
        Err(_) => plain,
    }
}

pub fn syntaxes() -> &'static SyntaxSet {
    static S: OnceLock<SyntaxSet> = OnceLock::new();
    S.get_or_init(SyntaxSet::load_defaults_nonewlines)
}

/// Text the grammar does not colour: the editor foreground.
const PLAIN: SStyle = SStyle {
    foreground: SColor { r: 0, g: 0, b: 0, a: 0 },
    background: SColor { r: 0, g: 0, b: 0, a: 0 },
    font_style: syntect::highlighting::FontStyle::empty(),
};

impl Buffer {
    pub(super) fn set_syntax(&mut self, syn: Option<&'static SyntaxReference>) {
        let syn = syn.unwrap_or_else(|| syntaxes().find_syntax_plain_text());
        self.lang = syn.name.clone();
        let look = theme::syntax();
        let start = (
            ParseState::new(syn),
            HighlightState::new(&Highlighter::new(&look.theme), ScopeStack::new()),
            semantic::Ctx::default(),
        );
        self.hl = Some(Box::new(HighlightCache { syntax: syn, states: vec![start], front: None, segs: Vec::new(), gen: look.gen, want: 0, spec: Vec::new(), stale_view: false }));
    }

    pub(super) fn invalidate(&mut self, line: usize) {
        if let Some(h) = &mut self.hl {
            // Back to the checkpoint at or above the edit; the pass resumes from its state.
            // An edit the pass has not reached yet changes nothing it has: its front state
            // stays (a resume from the checkpoint below would start on the wrong line).
            if line < h.segs.len() {
                let c = line / HL_CHECKPOINT;
                h.segs.truncate(c * HL_CHECKPOINT);
                h.states.truncate(c + 1);
                h.front = None;
            }
            h.spec.clear();
        }
    }

    /// Highlight lines up to `upto` (exclusive), resuming from the cached state:
    /// grammar scopes renamed to VS Code's (`semantic::alias`), themed, then the
    /// semantic pass for C/C++/Rust identifiers.
    /// Tokenise lines `..upto` (no view to colour ahead of the pass).
    pub fn highlight_upto(&mut self, upto: usize) {
        self.highlight_view(upto, upto);
    }

    /// Tokenise for a view of lines `start..end`. The sequential pass (exact: syntect's
    /// state runs from the top) works toward the furthest line any view asked for, but
    /// inside a draw only until the frame's budget is spent, one line at the least (a page
    /// down fits the budget). View lines it has not reached yet (a jump to the end) are
    /// tokenised from a fresh state just above the view instead, close for most code, until
    /// the pass gets there. `hl_pending` tells when to draw again.
    pub fn highlight_view(&mut self, start: usize, end: usize) {
        let Some(h) = &mut self.hl else { return };
        let look = theme::syntax();
        let hl = Highlighter::new(&look.theme);
        if h.gen != look.gen {
            // A settings reload swapped the theme: recolour from the top.
            h.gen = look.gen;
            h.segs.clear();
            h.states.truncate(1);
            h.states[0] = (ParseState::new(h.syntax), HighlightState::new(&hl, ScopeStack::new()), Default::default());
            h.front = None;
            h.spec.clear();
        }
        let lang = semantic::lang(&h.syntax.name);
        let n = self.lines.len();
        let end = end.min(n);
        h.want = h.want.max(end).min(n);
        let mut done = 0;
        while h.segs.len() < h.want {
            let i = h.segs.len();
            if done > 0 && out_of_time() {
                break;
            }
            // Without a front state the prefix ends on a checkpoint (`invalidate`, a reset).
            let mut st = h.front.take().unwrap_or_else(|| h.states[i / HL_CHECKPOINT].clone());
            let segs = tokenise(&self.lines[i], &mut st, &hl, &look, lang);
            h.segs.push(segs);
            if (i + 1) % HL_CHECKPOINT == 0 {
                h.states.push(st.clone());
            }
            h.front = Some(st);
            done += 1;
        }
        let have = h.segs.len();
        if start < end {
            h.stale_view = have < end;
        }
        h.spec.retain(|(f, v)| have < f + v.len()); // the exact pass has caught up with these
        // Only a view (start < end) gets speculative lines: the minimap asks with none.
        let from = start.saturating_sub(HL_SPEC_CONTEXT).max(have);
        let covered = h.spec.iter().any(|(f, v)| *f <= from && f + v.len() >= end);
        if start < end && have < end && !covered {
            let mut st = (ParseState::new(h.syntax), HighlightState::new(&hl, ScopeStack::new()), Default::default());
            if h.spec.len() >= 4 {
                h.spec.remove(0);
            }
            h.spec.push((from, self.lines[from..end].iter().map(|l| tokenise(l, &mut st, &hl, &look, lang)).collect()));
            #[cfg(test)]
            SPEC_BUILDS.with(|c| c.set(c.get() + 1));
        }
    }

    /// The exact pass still has lines a view asked for: draw again soon. It never stays
    /// true while the buffer is drawn: every frame does at least one line, toward a target
    /// no larger than the buffer.
    pub fn hl_pending(&self) -> bool {
        self.hl.as_ref().is_some_and(|h| h.segs.len() < h.want.min(self.lines.len()) || h.stale_view)
    }

    /// A line's segments: exact, else the speculative ones of a far view, else None
    /// (drawn in the editor's foreground).
    pub fn segs(&self, line: usize) -> Option<&[(usize, SStyle)]> {
        let h = self.hl.as_ref()?;
        h.segs.get(line).or_else(|| h.spec.iter().rev().find_map(|(f, v)| v.get(line.checked_sub(*f)?))).map(Vec::as_slice)
    }

    pub fn syntax_name(&self) -> &str {
        self.hl.as_ref().map_or("Plain Text", |h| &h.syntax.name)
    }
}
