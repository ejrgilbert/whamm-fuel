//! Control-flow graph for a single Wasm function body.

use std::collections::{HashMap, HashSet};
use wirm::wasmparser::Operator;

pub type NodeId = usize;

/// Instruction-level control-flow graph of one function body.
#[derive(Debug)]
pub struct Cfg {
    /// Number of instructions, `exit == n`.
    pub n: usize,
    /// `succs[i]` are the control-flow successors of node `i` (deduped, order-preserving).
    pub succs: Vec<Vec<NodeId>>,
    /// `preds[i]` are the control-flow predecessors of node `i`.
    pub preds: Vec<Vec<NodeId>>,
    /// The exit node id (`== n`). It has no successors.
    pub exit: NodeId,
    /// For each `Block`/`Loop`/`If` instruction, the index of its matching `End`.
    pub matching_end: Vec<Option<usize>>,
    /// For each `If` instruction that has an `Else`, the index of that `Else`.
    pub matching_else: Vec<Option<usize>>,
    /// For each `br_table` instruction, the resolved successor node per whamm
    /// `target` index: the explicit targets `0..num_targets` in order, followed by
    /// the default target at index `num_targets`. `None` for every other instruction.
    pub br_table_targets: Vec<Option<Vec<NodeId>>>,
    /// Every `loop` in the body, in instruction order.
    pub loops: Vec<LoopRegion>,
}

/// A `loop` instruction and its matching `End`. The loop body is the span
/// `header + 1 .. end`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopRegion {
    /// Index of the `Loop` instruction.
    pub header: usize,
    /// Index of the matching `End` instruction.
    pub end: usize,
}

impl LoopRegion {
    /// Whether instruction `i` is part of this loop.
    pub fn contains(&self, i: usize) -> bool {
        i >= self.header && i <= self.end
    }
}

/// Whether instruction `i` belongs to the region `[start, end)` and is not inside
/// a nested loop.
pub fn region_owns(start: usize, end: usize, loops: &[LoopRegion], i: usize) -> bool {
    i >= start
        && i < end
        && !loops
            .iter()
            .any(|l| l.header >= start && l.header < end && l.contains(i))
}

impl Cfg {
    /// Build the CFG for a function `body` (the full operator stream, whose final
    /// op is the function's implicit `End`).
    pub fn build(body: &[Operator]) -> Cfg {
        let n = body.len();
        let exit = n;
        let (matching_end, matching_else) = match_brackets(body);

        let mut succs: Vec<Vec<NodeId>> = vec![Vec::new(); n + 1];
        let mut br_table_targets: Vec<Option<Vec<NodeId>>> = vec![None; n];
        let mut loops: Vec<LoopRegion> = Vec::new();
        // Stack of branch targets
        let mut frames: Vec<NodeId> = Vec::new();

        let resolve = |frames: &[NodeId], depth: u32| -> NodeId {
            let depth = depth as usize;
            if depth < frames.len() {
                frames[frames.len() - 1 - depth]
            } else {
                exit
            }
        };

        for i in 0..n {
            let fallthrough = if i + 1 < n { i + 1 } else { exit };
            match &body[i] {
                Operator::Block { .. } => {
                    succs[i].push(i + 1);
                    // `br` to a block lands just after its `End`.
                    frames.push(matching_end[i].unwrap() + 1);
                }
                Operator::Loop { .. } => {
                    succs[i].push(i + 1);
                    // `br` to a loop lands back at the loop header.
                    frames.push(i + 1);
                    loops.push(LoopRegion {
                        header: i,
                        end: matching_end[i].unwrap(),
                    });
                }
                Operator::If { .. } => {
                    // cond true -> then-arm (fallthrough)
                    succs[i].push(i + 1);
                    // cond false -> else-arm if present, else past the `End`.
                    let false_target = match matching_else[i] {
                        Some(else_idx) => else_idx + 1,
                        None => matching_end[i].unwrap() + 1,
                    };
                    succs[i].push(false_target);
                    // `br` to an if lands just after its `End`.
                    frames.push(matching_end[i].unwrap() + 1);
                }
                Operator::Else => {
                    // Reached at the end of the if-true body, skip the else arm
                    // by going to if's end!
                    succs[i].push(*frames.last().unwrap());
                }
                Operator::End => {
                    succs[i].push(fallthrough);
                    // The function-end `End` has no open frame to close.
                    frames.pop();
                }
                Operator::Br { relative_depth } => {
                    succs[i].push(resolve(&frames, *relative_depth));
                }
                Operator::BrIf { relative_depth } => {
                    succs[i].push(resolve(&frames, *relative_depth)); // taken
                    succs[i].push(fallthrough); // not taken
                }
                Operator::BrTable { targets } => {
                    let mut resolved = Vec::new();
                    for t in targets.targets() {
                        resolved.push(resolve(&frames, t.expect("valid br_table target")));
                    }
                    resolved.push(resolve(&frames, targets.default()));
                    succs[i].extend(resolved.iter().copied());
                    br_table_targets[i] = Some(resolved);
                }
                Operator::Return => succs[i].push(exit),
                // Traps / never-returns: keep the graph connected to `exit`.
                Operator::Unreachable => succs[i].push(exit),
                _ => succs[i].push(fallthrough),
            }
        }

        // Dedup successors (e.g. a `br_table` with repeated targets) while keeping
        // first-seen order, then derive predecessors.
        let mut preds: Vec<Vec<NodeId>> = vec![Vec::new(); n + 1];
        for (i, succ) in succs.iter_mut().enumerate().take(n) {
            let mut seen = HashSet::new();
            succ.retain(|s| seen.insert(*s));
            for &s in succ.iter() {
                preds[s].push(i);
            }
        }

        Cfg {
            n,
            succs,
            preds,
            exit,
            matching_end,
            matching_else,
            br_table_targets,
            loops,
        }
    }

    /// Immediate post-dominators, computed as immediate dominators on the reverse
    /// CFG rooted at `exit` (Cooper-Harvey-Kennedy). `ipdom[exit] == exit`.
    /// Nodes with no path to `exit` (e.g. an infinite loop) get `None`.
    ///
    /// Not yet consumed by the slicer: under the current cost model (every op costs
    /// 1 and every branch is kept) control dependence reduces to the structural
    /// closure `slice.rs` already computes. It's kept as the foundation for pruning
    /// branches whose arms are provably equal-cost.
    #[allow(dead_code)]
    pub fn post_dominators(&self) -> Vec<Option<NodeId>> {
        let total = self.n + 1;
        let root = self.exit;

        // DFS from `exit` over reverse edges (a reverse-CFG successor of `u` is a
        // CFG predecessor of `u`) to get a postorder, then reverse-postorder.
        let mut postorder = Vec::with_capacity(total);
        let mut visited = vec![false; total];
        let mut stack: Vec<(NodeId, usize)> = vec![(root, 0)];
        visited[root] = true;
        while let Some((u, child_i)) = stack.pop() {
            if child_i < self.preds[u].len() {
                stack.push((u, child_i + 1));
                let v = self.preds[u][child_i];
                if !visited[v] {
                    visited[v] = true;
                    stack.push((v, 0));
                }
            } else {
                postorder.push(u);
            }
        }

        // postorder number (position in postorder); higher == closer to root.
        let mut po_num = vec![usize::MAX; total];
        for (idx, &node) in postorder.iter().enumerate() {
            po_num[node] = idx;
        }

        const UNDEF: usize = usize::MAX;
        let mut idom = vec![UNDEF; total];
        idom[root] = root;

        let intersect = |mut a: NodeId, mut b: NodeId, idom: &[NodeId]| -> NodeId {
            while a != b {
                while po_num[a] < po_num[b] {
                    a = idom[a];
                }
                while po_num[b] < po_num[a] {
                    b = idom[b];
                }
            }
            a
        };

        let rpo: Vec<NodeId> = postorder.iter().rev().copied().collect();
        let mut changed = true;
        while changed {
            changed = false;
            for &b in &rpo {
                if b == root {
                    continue;
                }
                // reverse-CFG predecessors of `b` are its CFG successors.
                let mut new_idom = UNDEF;
                for &p in &self.succs[b] {
                    if idom[p] != UNDEF {
                        new_idom = if new_idom == UNDEF {
                            p
                        } else {
                            intersect(p, new_idom, &idom)
                        };
                    }
                }
                if new_idom != UNDEF && idom[b] != new_idom {
                    idom[b] = new_idom;
                    changed = true;
                }
            }
        }

        idom.into_iter()
            .map(|d| if d == UNDEF { None } else { Some(d) })
            .collect()
    }

    /// Control-dependence relation (Ferrante-Ottenstein-Warren): maps each node to
    /// the set of *branch* nodes (those with ≥2 successors) it is control-dependent
    /// on. A node `x` is control-dependent on branch `a` if some successor of `a`
    /// leads to `x` unavoidably while another can bypass it.
    ///
    /// See [`Cfg::post_dominators`] for why this isn't wired into the slicer yet.
    #[allow(dead_code)]
    pub fn control_dependence(&self, ipdom: &[Option<NodeId>]) -> HashMap<NodeId, HashSet<NodeId>> {
        let mut cd: HashMap<NodeId, HashSet<NodeId>> = HashMap::new();
        for a in 0..self.n {
            if self.succs[a].len() < 2 {
                continue; // not a branch: creates no control dependence
            }
            let stop = ipdom[a]; // parent of `a` in the post-dom tree
            for &b in &self.succs[a] {
                // Walk up the post-dom tree from `b` until reaching `ipdom[a]`,
                // marking every node on the way as control-dependent on `a`.
                let mut cur = Some(b);
                while let Some(node) = cur {
                    if Some(node) == stop {
                        break;
                    }
                    cd.entry(node).or_default().insert(a);
                    let next = ipdom[node];
                    if next == Some(node) {
                        break; // reached a fixed point (the exit)
                    }
                    cur = next;
                }
            }
        }
        cd
    }
}

/// For each `Block`/`Loop`/`If`, find its matching `End`; for each `If` with an
/// `Else`, find that `Else`. The function's implicit final `End` matches nothing.
fn match_brackets(body: &[Operator]) -> (Vec<Option<usize>>, Vec<Option<usize>>) {
    let n = body.len();
    let mut matching_end = vec![None; n];
    let mut matching_else = vec![None; n];
    let mut stack: Vec<usize> = Vec::new();
    for (i, op) in body.iter().enumerate() {
        match op {
            Operator::Block { .. } | Operator::Loop { .. } | Operator::If { .. } => stack.push(i),
            Operator::Else => {
                if let Some(&open) = stack.last() {
                    matching_else[open] = Some(i);
                }
            }
            Operator::End => {
                if let Some(open) = stack.pop() {
                    matching_end[open] = Some(i);
                }
            }
            _ => {}
        }
    }
    (matching_end, matching_else)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wirm::wasmparser::BlockType;

    // Minimal `BlockType` for building test operators.
    fn bt() -> BlockType {
        BlockType::Empty
    }

    #[test]
    fn straight_line() {
        let body = vec![Operator::Nop, Operator::Nop, Operator::End];
        let cfg = Cfg::build(&body);
        assert_eq!(cfg.exit, 3);
        assert_eq!(cfg.succs[0], vec![1]);
        assert_eq!(cfg.succs[1], vec![2]);
        assert_eq!(cfg.succs[2], vec![3]); // func-end -> exit
    }

    #[test]
    fn block_with_br() {
        // block { br 0; nop } end(block) end(func)
        let body = vec![
            Operator::Block { blockty: bt() },  // 0
            Operator::Br { relative_depth: 0 }, // 1
            Operator::Nop,                      // 2
            Operator::End,                      // 3 (block)
            Operator::End,                      // 4 (func)
        ];
        let cfg = Cfg::build(&body);
        assert_eq!(cfg.matching_end[0], Some(3));
        assert_eq!(cfg.succs[0], vec![1]);
        assert_eq!(cfg.succs[1], vec![4]); // br 0 -> after block's end
        assert_eq!(cfg.succs[3], vec![4]);
        assert_eq!(cfg.succs[4], vec![5]); // -> exit
    }

    #[test]
    fn loop_with_br_if() {
        // loop { nop; br_if 0 } end(loop) end(func)
        let body = vec![
            Operator::Loop { blockty: bt() },     // 0
            Operator::Nop,                        // 1
            Operator::BrIf { relative_depth: 0 }, // 2
            Operator::End,                        // 3 (loop)
            Operator::End,                        // 4 (func)
        ];
        let cfg = Cfg::build(&body);
        assert_eq!(cfg.succs[0], vec![1]);
        assert_eq!(cfg.succs[2], vec![1, 3]); // taken: back to header; else fallthrough
        assert_eq!(cfg.loops, vec![LoopRegion { header: 0, end: 3 }]);
    }

    #[test]
    fn if_else_control_dependence() {
        // const; if { nop } else { nop } end(if) end(func)
        let body = vec![
            Operator::I32Const { value: 0 }, // 0
            Operator::If { blockty: bt() },  // 1
            Operator::Nop,                   // 2 (then)
            Operator::Else,                  // 3
            Operator::Nop,                   // 4 (else)
            Operator::End,                   // 5 (if)
            Operator::End,                   // 6 (func)
        ];
        let cfg = Cfg::build(&body);
        assert_eq!(cfg.matching_else[1], Some(3));
        assert_eq!(cfg.matching_end[1], Some(5));
        assert_eq!(cfg.succs[1], vec![2, 4]); // then-arm / else-arm
        assert_eq!(cfg.succs[2], vec![3]); // then-arm -> Else
        assert_eq!(cfg.succs[3], vec![6]); // Else -> after if's End
        assert_eq!(cfg.succs[4], vec![5]); // else-arm -> End
        assert_eq!(cfg.succs[5], vec![6]);

        let ipdom = cfg.post_dominators();
        assert_eq!(ipdom[1], Some(6)); // the `if` is post-dominated by its merge
        assert_eq!(ipdom[6], Some(7)); // merge -> exit

        let cd = cfg.control_dependence(&ipdom);
        // both arms (and their else/end delimiters) depend on the `If` at node 1
        assert!(cd[&2].contains(&1));
        assert!(cd[&4].contains(&1));
        // the condition and the merge are NOT control-dependent on the branch
        assert!(!cd.contains_key(&0));
        assert!(!cd.get(&6).map(|s| s.contains(&1)).unwrap_or(false));
    }

    #[test]
    fn if_without_else() {
        // const; if { nop } end(if) end(func)
        let body = vec![
            Operator::I32Const { value: 0 }, // 0
            Operator::If { blockty: bt() },  // 1
            Operator::Nop,                   // 2
            Operator::End,                   // 3 (if)
            Operator::End,                   // 4 (func)
        ];
        let cfg = Cfg::build(&body);
        assert_eq!(cfg.matching_else[1], None);
        assert_eq!(cfg.succs[1], vec![2, 4]); // then-arm / skip to after End
    }

    #[test]
    fn nested_br_to_outer() {
        // block { block { br 1 } end } end end(func)
        let body = vec![
            Operator::Block { blockty: bt() },  // 0
            Operator::Block { blockty: bt() },  // 1
            Operator::Br { relative_depth: 1 }, // 2
            Operator::End,                      // 3 (inner)
            Operator::End,                      // 4 (outer)
            Operator::End,                      // 5 (func)
        ];
        let cfg = Cfg::build(&body);
        assert_eq!(cfg.succs[2], vec![5]); // br 1 -> after outer block's End
    }

    #[test]
    fn early_return() {
        let body = vec![Operator::Return, Operator::Nop, Operator::End];
        let cfg = Cfg::build(&body);
        assert_eq!(cfg.succs[0], vec![3]); // return -> exit
        assert_eq!(cfg.succs[2], vec![3]);
    }
}
