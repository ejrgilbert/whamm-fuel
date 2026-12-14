use crate::analyze::{FuncState, InstrInfo, OpKind, Origin};
use crate::cfg::{region_owns, Cfg, LoopRegion};
use crate::cost::{variable_surcharge, OperatorCost, VarCost};
use crate::utils::{is_branching_op, op_spec_name};
use std::collections::{HashMap, HashSet, VecDeque};
use wirm::ir::id::{FunctionID, GlobalID, TypeID};
use wirm::ir::module::module_globals::{GlobalKind, ImportedGlobal, LocalGlobal};
use wirm::ir::module::module_types::Types;
use wirm::wasmparser::Operator;
use wirm::{DataType, Module};

/// Result of the slice analysis.
#[derive(Debug, Default)]
pub struct SliceResult {
    pub(crate) fid: u32,
    pub(crate) total_params: usize,
    /// Maps from instr_idx -> Slice
    /// There can be 1->many slices for a function
    /// due to how we're handling `loop` blocks!
    pub(crate) slices: HashMap<usize, Slice>,
}
impl SliceResult {
    fn new(fid: u32, total_params: usize) -> Self {
        Self {
            fid,
            total_params,
            ..Default::default()
        }
    }
    fn add_slice(&mut self, instr_idx: usize, slice: Slice) {
        self.slices.insert(instr_idx, slice);
    }
}
#[derive(Debug, Default)]
pub struct Slice {
    pub(crate) start_instr_idx: usize, // (inclusive)
    pub(crate) end_instr_idx: usize,   // (exclusive)
    pub(crate) spec_name: String,
    /// all instruction indices that are in the MAXIMAL backward slice (influencing control).
    pub(crate) max_slice: HashSet<usize>,
    /// all instruction indices that are in the MINIMAL backward slice (influencing control).
    pub(crate) min_slice: HashSet<usize>,
    /// all instruction indices that are included for support purposes (block structure)
    pub(crate) instrs_support: HashSet<usize>,
    /// local.get instruction indices that tie back to a
    /// function parameter that influence control
    /// remembers the parameter type as well.
    pub(crate) params: HashMap<(u32, usize), DataType>, // (local_id, instr_idx) -> datatype
    /// global.get instruction indices that influence control
    /// remembers the parameter type as well.
    pub(crate) globals: HashMap<(u32, usize), DataType>, // (local_id, instr_idx) -> datatype
    /// load instruction indices that influence control
    /// remembers the value's type as well.
    pub(crate) loads: HashMap<usize, DataType>,
    /// memory.size/memory.grow instruction indices that influence control
    /// with their results, which is always an i32.
    pub(crate) mem: HashMap<usize, DataType>,
    /// call instruction indices that influence control
    /// AND the actually-used result of that call
    /// remembers the value's type as well.
    pub(crate) calls: HashMap<(usize, usize), DataType>,
    /// call_indirect instruction indices that influence control
    /// AND the actually-used result of that call
    /// remembers the value's type as well.
    pub(crate) call_indirects: HashMap<(usize, usize), DataType>,

    /// This is for the minimum slice, stores the needed `taken` state
    pub(crate) taken: HashMap<usize, DataType>,
    /// This is for the minimum slice, stores the needed `target` state
    pub(crate) target: HashMap<usize, DataType>,

    /// variable-cost op instruction indices kept in this region
    pub(crate) var_cost: HashMap<usize, VarCost>,

    /// The loop info if this is a loop slice.
    pub(crate) loop_info: Option<LoopInfo>,
}

/// Where to charge fuel in the loop
#[derive(Debug, Clone)]
pub struct LoopInfo {
    /// The `loop` header instruction
    pub header: usize,
    /// Where to charge the loop when it could exit
    pub exits: Vec<usize>,
    /// The branches that re-enter this loop (its back-edges)
    pub back_edges: Vec<BackEdge>,
}

/// A branch whose control flow re-enters a loop header (a loop back-edge).
#[derive(Debug, Clone)]
pub struct BackEdge {
    /// The branching instruction index.
    pub instr: usize,
    /// The opcode spec name: `"br"`, `"br_if"`, or `"br_table"`.
    pub op: String,
    /// For `br_table`, the whamm `target` indices that jump to the loop header.
    pub targets: Vec<u32>,
}

pub fn slice_program(
    func_taints: &[FuncState],
    op_cost: &OperatorCost,
    wasm: &Module,
) -> Vec<SliceResult> {
    let mut results = Vec::new();
    for taint in func_taints.iter() {
        let lf = wasm
            .functions
            .unwrap_local(FunctionID(taint.fid))
            .unwrap_or_else(|_| panic!("No local function with ID: {}", taint.fid));
        let Some(Types::FuncType { params, .. }) = wasm.types.get(lf.ty_id) else {
            panic!("Should have found a function type!");
        };
        let body = lf.body.instructions.get_ops();
        let cfg = Cfg::build(body);
        let loops = &cfg.loops;

        let mut result = SliceResult::new(taint.fid, taint.total_params);
        // The whole function body is one region; each loop body is an additional
        // region (generating its own function that models a single iteration).
        slice_region(
            &mut result,
            taint.fid,
            String::new(),
            0,
            body.len(),
            &taint.instrs,
            params,
            loops,
            op_cost,
            wasm,
            None,
        );
        for l in loops {
            // the loop body is `header + 1 .. end`
            slice_region(
                &mut result,
                taint.fid,
                format!("_loop_at_{}", l.header),
                l.header + 1,
                l.end,
                &taint.instrs,
                params,
                loops,
                op_cost,
                wasm,
                Some(loop_info(&cfg, l, body)),
            );
        }
        results.push(result);
    }
    results
}

fn loop_info(cfg: &Cfg, l: &LoopRegion, body: &[Operator]) -> LoopInfo {
    let back_target = l.header + 1;
    let mut exits = Vec::new();
    let mut back_edges = Vec::new();
    // Indexes several parallel per-instruction arrays, so a range loop is clearest.
    #[allow(clippy::needless_range_loop)]
    for i in (l.header + 1)..=l.end {
        // find the exit points of a loop body
        if cfg.succs[i].iter().any(|&s| s > l.end) {
            exits.push(i);
        }
        // find the branches that re-enter the loop header
        if is_branching_op(&body[i]) && cfg.succs[i].contains(&back_target) {
            let targets = match &cfg.br_table_targets[i] {
                // For a `br_table`, pin down which target slots re-enter the loop.
                Some(resolved) => resolved
                    .iter()
                    .enumerate()
                    .filter(|(_, &node)| node == back_target)
                    .map(|(idx, _)| idx as u32)
                    .collect(),
                None => Vec::new(),
            };
            back_edges.push(BackEdge {
                instr: i,
                op: op_spec_name(&body[i]).to_string(),
                targets,
            });
        }
    }
    LoopInfo {
        header: l.header,
        exits,
        back_edges,
    }
}

/// Backward slice over the region `[start, end)` of a function body, excludes nested loops.
#[allow(clippy::too_many_arguments)]
fn slice_region(
    result: &mut SliceResult,
    fid: u32,
    spec_name: String,
    start: usize,
    end: usize,
    instrs_info: &[InstrInfo],
    func_params: &[DataType],
    loops: &[LoopRegion],
    op_cost: &OperatorCost,
    wasm: &Module,
    loop_info: Option<LoopInfo>,
) {
    let op_at = |instr_idx: usize| -> &Operator {
        let lf = wasm
            .functions
            .unwrap_local(FunctionID(fid))
            .unwrap_or_else(|_| panic!("No local function with ID: {fid}"));
        lf.body.instructions.get_ops().get(instr_idx).unwrap()
    };

    let mut worklist: VecDeque<Origin> = VecDeque::new();
    let mut included_instrs: HashSet<usize> = HashSet::new();
    // TODO -- track this as included instruction results! Not as the value at the end of a function!
    let mut included_params: HashMap<(u32, usize), DataType> = HashMap::new();
    let mut included_globals: HashMap<(u32, usize), DataType> = HashMap::new();
    let mut included_loads: HashMap<usize, DataType> = HashMap::new();
    let mut included_mem: HashMap<usize, DataType> = HashMap::new();
    let mut included_calls: HashMap<(usize, usize), DataType> = HashMap::new(); // the call_idx AND the result_idx used
    let mut included_call_indirects: HashMap<(usize, usize), DataType> = HashMap::new();

    // Seed the worklist from the control instructions owned by this region.
    for (i, info) in instrs_info.iter().enumerate().take(end).skip(start) {
        if !region_owns(start, end, loops, i) {
            continue;
        }
        if let OpKind::Control = info.kind {
            for inp in &info.inputs {
                worklist.push_back(inp.clone());
            }
            included_instrs.insert(i);
        }
    }

    // Trace origins backwards
    while let Some(origin) = worklist.pop_front() {
        match origin {
            Origin::Instr { instr_idx } => {
                if !region_owns(start, end, loops, instr_idx) {
                    continue;
                }
                // if this instruction already included, skip
                if !included_instrs.insert(instr_idx) {
                    continue;
                }
                for inp in instrs_info[instr_idx].inputs.clone() {
                    worklist.push_back(inp);
                }
            }

            Origin::Load { instr_idx } => {
                let load_ty = match op_at(instr_idx) {
                    Operator::I32Load { .. }
                    | Operator::I32Load8S { .. }
                    | Operator::I32Load8U { .. }
                    | Operator::I32Load16S { .. }
                    | Operator::I32Load16U { .. } => DataType::I32,
                    Operator::I64Load { .. }
                    | Operator::I64Load8S { .. }
                    | Operator::I64Load8U { .. }
                    | Operator::I64Load16S { .. }
                    | Operator::I64Load16U { .. }
                    | Operator::I64Load32S { .. }
                    | Operator::I64Load32U { .. } => DataType::I64,
                    Operator::F32Load { .. } => DataType::F32,
                    Operator::F64Load { .. } => DataType::F64,
                    op => panic!("Load opcode not supported: {op:?}"),
                };

                // Mark the load itself as influencing control
                if included_loads.insert(instr_idx, load_ty).is_some() {
                    continue;
                }

                // also include the load instruction index in the instr set
                included_instrs.insert(instr_idx);
            }

            Origin::Mem { instr_idx } => {
                // memory.size/memory.grow both produce a single i32 result.
                if included_mem.insert(instr_idx, DataType::I32).is_some() {
                    continue;
                }
                // also include the memory op instruction index in the instr set
                included_instrs.insert(instr_idx);
            }

            Origin::Call {
                instr_idx,
                result_idx,
            } => {
                let call_arg_ty = match op_at(instr_idx) {
                    Operator::Call { function_index } => {
                        let Some(Types::FuncType { results, .. }) = wasm
                            .types
                            .get(wasm.functions.get_type_id(FunctionID(*function_index)))
                        else {
                            panic!("Should have found a function type!");
                        };
                        *results.get(result_idx).unwrap()
                    }
                    op => panic!("Call opcode not supported: {op:?}"),
                };

                // Mark the call itself as influencing control
                if included_calls
                    .insert((instr_idx, result_idx), call_arg_ty)
                    .is_some()
                {
                    continue;
                }
                // also include the call instruction index in the instr set
                included_instrs.insert(instr_idx);
            }

            Origin::CallIndirect {
                instr_idx,
                result_idx,
            } => {
                let call_arg_ty = match op_at(instr_idx) {
                    Operator::CallIndirect { type_index, .. } => {
                        let Some(Types::FuncType { results, .. }) =
                            wasm.types.get(TypeID(*type_index))
                        else {
                            panic!("Should have found a function type!");
                        };
                        *results.get(result_idx).unwrap()
                    }
                    op => panic!("CallIndirect opcode not supported: {op:?}"),
                };

                // Mark the call itself as influencing control
                if included_call_indirects
                    .insert((instr_idx, result_idx), call_arg_ty)
                    .is_some()
                {
                    continue;
                }
                // also include the call instruction index in the instr set
                included_instrs.insert(instr_idx);
            }

            Origin::Global { gid, instr_idx } => {
                let kind = wasm.globals.get_kind(GlobalID(gid));
                let (GlobalKind::Local(LocalGlobal { ty, .. })
                | GlobalKind::Import(ImportedGlobal { ty, .. })) = kind;
                let global_ty = DataType::from(ty.content_type);

                included_globals.insert((gid, instr_idx), global_ty);
                // also include the instruction index in the instr set
                included_instrs.insert(instr_idx);
            }

            Origin::Param { lid, instr_idx } => {
                let param_ty = *func_params.get(lid as usize).unwrap();
                included_params.insert((lid, instr_idx), param_ty);
                // also include the instruction index in the instr set
                included_instrs.insert(instr_idx);
            }

            Origin::Untracked => {}
        }
    }

    // Forward-scan the region for variable-cost ops.
    let mut included_var_cost: HashMap<usize, VarCost> = HashMap::new();
    for i in start..end {
        if region_owns(start, end, loops, i) {
            if let Some(var_cost) = variable_surcharge(op_at(i), op_cost) {
                included_var_cost.insert(i, var_cost);
            }
        }
    }

    result.add_slice(
        start,
        Slice {
            start_instr_idx: start,
            end_instr_idx: end,
            spec_name,
            max_slice: included_instrs,
            params: included_params,
            globals: included_globals,
            loads: included_loads,
            mem: included_mem,
            calls: included_calls,
            call_indirects: included_call_indirects,
            var_cost: included_var_cost,
            loop_info,
            ..Default::default()
        },
    );
}

// ===================
// ==== STRUCTURE ====
// ===================
// The generated fuel function is a structured walk over the original op stream
// that keeps the sliced (branch-influencing) instructions. For that walk to be
// valid Wasm and to attribute cost to the right path, it must also keep the
// surrounding control *structure*. We derive exactly that structure from the CFG:
//
//   - every unconditional control transfer in the region (`br`/`br_table`/`return`;
//     the conditional ones are already in `max_slice`) is kept, and
//   - for every kept instruction, the enclosing `block`/`loop`/`if` constructs
//     (and their matching `else`/`end`) are kept, so nesting and relative branch
//     depths stay intact.
//
// A `block`/`loop`/`if` that encloses nothing we keep is dropped (its straight-line
// cost folds into the linear accumulation in codegen).

pub fn save_structure(slices: &mut [SliceResult], funcs: &[FuncState], wasm: &Module) {
    for (result, func) in slices.iter_mut().zip(funcs.iter()) {
        let lf = wasm
            .functions
            .unwrap_local(FunctionID(func.fid))
            .unwrap_or_else(|_| panic!("No local function with ID: {}", func.fid));
        let body = lf.body.instructions.get_ops();
        let cfg = Cfg::build(body);
        let enclosing = enclosing_constructs(body);
        let loops = &cfg.loops;
        for slice in result.slices.values_mut() {
            slice.instrs_support = compute_support(slice, body, &cfg, &enclosing, loops);
        }
    }
}

/// For each instruction, the indices of the `block`/`loop`/`if` constructs that
/// enclose it.
fn enclosing_constructs(body: &[Operator]) -> Vec<Vec<usize>> {
    let mut out = vec![Vec::new(); body.len()];
    let mut stack: Vec<usize> = Vec::new();
    for (i, op) in body.iter().enumerate() {
        out[i] = stack.clone();
        match op {
            Operator::Block { .. } | Operator::Loop { .. } | Operator::If { .. } => stack.push(i),
            Operator::End => {
                stack.pop();
            }
            _ => {}
        }
    }
    out
}

/// Compute the structural support set for one slice (within its `[start, end)`
/// region), given the CFG and precomputed enclosing constructs.
fn compute_support(
    slice: &Slice,
    body: &[Operator],
    cfg: &Cfg,
    enclosing: &[Vec<usize>],
    loops: &[LoopRegion],
) -> HashSet<usize> {
    let start = slice.start_instr_idx;
    let end = slice.end_instr_idx;
    let mut support: HashSet<usize> = HashSet::new();

    // 1. Keep unconditional control transfers in the region (conditional branches
    //    are already in `max_slice`).
    for (i, op) in body.iter().enumerate().take(end).skip(start) {
        if region_owns(start, end, loops, i)
            && (is_branching_op(op) || matches!(op, Operator::Return))
            && !slice.max_slice.contains(&i)
        {
            support.insert(i);
        }
    }

    // 2. Keep the control structure enclosing everything we keep (sliced ops + the
    //    transfers from step 1). `br` can only target an enclosing construct, so this
    //    closure also covers every kept branch's target.
    let keep_structure_for: Vec<usize> = slice
        .max_slice
        .iter()
        .copied()
        .chain(support.iter().copied())
        .collect();
    for x in keep_structure_for {
        for &opener in &enclosing[x] {
            if !region_owns(start, end, loops, opener) {
                continue; // belongs to an outer region (e.g. the enclosing loop)
            }
            for idx in [
                Some(opener),
                cfg.matching_else[opener],
                cfg.matching_end[opener],
            ]
            .into_iter()
            .flatten()
            {
                if region_owns(start, end, loops, idx) && !slice.max_slice.contains(&idx) {
                    support.insert(idx);
                }
            }
        }
    }

    support
}
