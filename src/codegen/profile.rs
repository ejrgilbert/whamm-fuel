//! The requested-state model for what a program slice needs to capture to run.

use crate::cost::VarCost;
use crate::slice::{BackEdge, Slice};
use crate::utils::op_spec_name;
use std::collections::HashMap;
use std::fmt::{Display, Formatter};
use wirm::wasmparser::Operator;
use wirm::DataType;

/// A generated fuel slice function and the state needed to drive it.
#[derive(Default)]
pub struct GeneratedFunc {
    // the FID of the original program we're targeting
    pub fid: u32,
    // this slice's index within the generated slice module
    pub gen_fid: u32,
    pub fname: String,

    /// The function's param list ordered by `slot`
    pub profile: Vec<ProfileParam>,
    pub invoke: InvokeSite,
}
impl From<CodeGenState> for GeneratedFunc {
    fn from(value: CodeGenState) -> Self {
        Self {
            fid: value.fid,
            gen_fid: value.gen_fid,
            fname: value.fname,
            profile: value.profile,
            invoke: value.invoke,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProfileParam {
    pub slot: u32,
    pub ty: DataType,
    /// Where to capture this in the original program
    pub instr_idx: usize,
    /// The whamm `wasm:opcode:<name>` spec name
    pub opcode: String,
    pub capture: Capture,
}

#[derive(Debug, Clone)]
pub enum Capture {
    Arg(usize),
    Res(usize),
    Taken,
    Target,
}
impl Capture {
    /// Coarse grouping for the debug dump (codegen keys off the variant directly).
    pub fn category(&self) -> &'static str {
        match self {
            Capture::Arg(_) => "operand captures",
            Capture::Res(_) => "result captures",
            Capture::Taken => "taken captures",
            Capture::Target => "target captures",
        }
    }
}
impl Display for Capture {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Capture::Taken => write!(f, "taken"),
            Capture::Target => write!(f, "target"),
            Capture::Arg(n) => write!(f, "arg{n}"),
            Capture::Res(n) => write!(f, "res{n}"),
        }
    }
}

#[derive(Debug, Default)]
pub enum InvokeSite {
    #[default]
    FuncExit,
    Loop {
        header: usize,
        back_edges: Vec<BackEdge>,
        exits: Vec<usize>,
    },
}

/// How to generate an op from the original program to the slice
pub(crate) enum Splice {
    /// Replace the op: push these slots instead of executing it.
    Replace(Vec<u32>),
    /// Push these slots, then emit the op unchanged.
    Precede(Vec<u32>),
    /// No captured state to splice; emit the op unchanged.
    Keep,
}

#[derive(Default)]
pub(crate) struct CodeGenState {
    // the FID of the original program we're targeting
    pub(crate) fid: u32,
    // this slice's index within the generated slice module
    pub(crate) gen_fid: u32,
    pub(crate) fname: String,

    /// The ordered params of the slice
    profile: Vec<ProfileParam>,
    /// instr_idx -> indices into `profile` (slot order), for codegen lookups.
    by_instr: HashMap<usize, Vec<usize>>,
    invoke: InvokeSite,

    // Running cost of the current basic block. Flushed (as a fuel decrement) when
    // we reach a branch, then reset to 0.
    curr_cost: i64,
}
impl CodeGenState {
    pub(crate) fn new_max(slice: &Slice, body: &[Operator]) -> (Self, Vec<DataType>) {
        // The push order defines the parameter layout; keep it stable.
        // Single-result sources capture res0; calls capture the specific result used.
        let mut b = ProfileBuilder::new(body);
        b.extend_results(slice.params.iter().map(|((_, idx), ty)| (*idx, 0, *ty)));
        b.extend_results(slice.globals.iter().map(|((_, idx), ty)| (*idx, 0, *ty)));
        b.extend_results(slice.loads.iter().map(|(idx, ty)| (*idx, 0, *ty)));
        b.extend_results(slice.mem.iter().map(|(idx, ty)| (*idx, 0, *ty)));
        b.extend_results(slice.calls.iter().map(|((op, res), ty)| (*op, *res, *ty)));
        b.extend_results(
            slice
                .call_indirects
                .iter()
                .map(|((op, res), ty)| (*op, *res, *ty)),
        );
        b.extend_var_cost(&slice.var_cost);
        Self::build(b.params, invoke_for(slice))
    }
    pub(crate) fn new_min(slice: &Slice, body: &[Operator]) -> (Self, Vec<DataType>) {
        let mut b = ProfileBuilder::new(body);
        b.extend_taken(&slice.taken);
        b.extend_target(&slice.target);
        b.extend_var_cost(&slice.var_cost);
        Self::build(b.params, invoke_for(slice))
    }
    fn build(profile: Vec<ProfileParam>, invoke: InvokeSite) -> (Self, Vec<DataType>) {
        let used_params = profile.iter().map(|p| p.ty).collect();
        let mut by_instr: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, p) in profile.iter().enumerate() {
            by_instr.entry(p.instr_idx).or_default().push(i);
        }
        (
            Self {
                profile,
                by_instr,
                invoke,
                ..Self::default()
            },
            used_params,
        )
    }

    /// Profile params captured at `opidx`, in slot order.
    fn params_at(&self, opidx: usize) -> impl Iterator<Item = &ProfileParam> {
        self.by_instr
            .get(&opidx)
            .into_iter()
            .flatten()
            .map(|&i| &self.profile[i])
    }

    /// How to weave captured state into the generated function at `opidx`
    pub(crate) fn splice_at(&self, opidx: usize) -> Splice {
        let mut replace = Vec::new();
        let mut precede = Vec::new();
        for p in self.params_at(opidx) {
            match p.capture {
                // A re-derived result value substitutes for (re-)executing the op.
                Capture::Res(_) => replace.push(p.slot),
                // The branch keeps executing and consumes the replayed outcome.
                Capture::Taken => precede.push(p.slot),
                // The branch keeps executing and consumes the replayed outcome.
                Capture::Target => precede.push(p.slot),
                // An operand folded into the fuel surcharge by `emit_var_cost`.
                Capture::Arg(_) => {}
            }
        }
        // In practice an op falls into exactly one mode.
        if !replace.is_empty() {
            Splice::Replace(replace)
        } else if !precede.is_empty() {
            Splice::Precede(precede)
        } else {
            Splice::Keep
        }
    }

    /// The slot holding the captured variable-cost amount for `opidx`, if any.
    pub(crate) fn var_cost_slot(&self, opidx: usize) -> Option<u32> {
        self.params_at(opidx)
            .find(|p| matches!(p.capture, Capture::Arg(_)))
            .map(|p| p.slot)
    }

    // ----- COST
    pub(crate) fn curr_cost(&self) -> i64 {
        self.curr_cost
    }
    pub(crate) fn add_cost(&mut self, cost: i64) {
        self.curr_cost += cost;
    }
    pub(crate) fn reset_cost(&mut self) {
        self.curr_cost = 0;
    }
}

fn invoke_for(slice: &Slice) -> InvokeSite {
    match &slice.loop_info {
        None => InvokeSite::FuncExit,
        Some(li) => InvokeSite::Loop {
            header: li.header,
            back_edges: li.back_edges.clone(),
            exits: li.exits.clone(),
        },
    }
}

/// Builds the ordered profile one entry at a time.
struct ProfileBuilder<'a> {
    /// in-order params
    params: Vec<ProfileParam>,
    /// The original function body, to name the opcode at each capture site.
    body: &'a [Operator<'a>],
}
impl<'a> ProfileBuilder<'a> {
    fn new(body: &'a [Operator<'a>]) -> Self {
        Self {
            params: Vec::new(),
            body,
        }
    }
    fn push(&mut self, instr_idx: usize, ty: DataType, capture: Capture) {
        let slot = self.params.len() as u32;
        let opcode = op_spec_name(&self.body[instr_idx]).to_string();
        self.params.push(ProfileParam {
            slot,
            ty,
            instr_idx,
            opcode,
            capture,
        });
    }
    /// Capture a specific result of the op at each `instr_idx`.
    fn extend_results(&mut self, entries: impl IntoIterator<Item = (usize, usize, DataType)>) {
        let mut sorted: Vec<(usize, usize, DataType)> = entries.into_iter().collect();
        sorted.sort_by_key(|(instr_idx, result_idx, _)| (*instr_idx, *result_idx));
        for (instr_idx, result_idx, ty) in sorted {
            self.push(instr_idx, ty, Capture::Res(result_idx));
        }
    }
    fn extend_var_cost(&mut self, var_cost: &HashMap<usize, VarCost>) {
        let mut sorted: Vec<&usize> = var_cost.keys().collect();
        sorted.sort();
        for opidx in sorted {
            let VarCost {
                amount_ty, arg_num, ..
            } = &var_cost[opidx];
            self.push(*opidx, *amount_ty, Capture::Arg(*arg_num));
        }
    }
    fn extend_taken(&mut self, taken: &HashMap<usize, DataType>) {
        let mut sorted: Vec<&usize> = taken.keys().collect();
        sorted.sort();
        for instr_idx in sorted {
            self.push(*instr_idx, taken[instr_idx], Capture::Taken);
        }
    }
    fn extend_target(&mut self, target: &HashMap<usize, DataType>) {
        let mut sorted: Vec<&usize> = target.keys().collect();
        sorted.sort();
        for instr_idx in sorted {
            self.push(*instr_idx, target[instr_idx], Capture::Target);
        }
    }
}
