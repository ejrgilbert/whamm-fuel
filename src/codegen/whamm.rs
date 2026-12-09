use std::collections::HashMap;
use std::path::PathBuf;
use clap::Parser;
use crate::codegen::{GeneratedFunc, ReqState, StackVal, StateType};
use indoc::formatdoc;
use wirm::DataType;
use crate::config::SliceType;

pub fn codegen(slice_wasm_path: &PathBuf, slice_type: SliceType, meta: &HashMap<u32, Vec<GeneratedFunc>>) -> String {
    let mut s = String::new();
    preamble(&mut s, slice_wasm_path);
    probes(&mut s, &slice_type, meta);

    s
}

fn preamble(s: &mut String, slice_wasm_path: &PathBuf) {
    s.push_str(&formatdoc!(r#"
    // This is the domain-specific implementation of fuel for the host
    // if it reaches 0, it does whatever it wants to to handle it.
    use fuel;

    // The path to the generated program slice functions
    var gen_fuel_path: string = "{}";
    "#, slice_wasm_path.display()));
}

fn probes(s: &mut String, slice_type: &SliceType, meta: &HashMap<u32, Vec<GeneratedFunc>>) {

    let mut sorted: Vec<&u32> = meta.keys().collect();
    sorted.sort();
    for fid in sorted.iter() {
        let gen_funcs = &meta[*fid];
        for GeneratedFunc {
            fid,
            fname,
            req_state: all_req_state
        } in gen_funcs.iter() {
            s.push_str(&formatdoc!(r#"

            // Requested state for (fid:{fid},fname:{fname})
            "#));
            s.push_str("{");
            instr_for_slice(s, slice_type, *fid, fname, all_req_state);
            s.push_str("\n}\n");
        }
    }
}

fn instr_for_slice(s: &mut String, slice_type: &SliceType, fid: u32, fname: &str, all_req_state: &HashMap<StateType, HashMap<usize, ReqState>>) {
    let mut store = FrameStorage::default();
    let mut probe_decls = String::new();
    for (state_type, req_state) in all_req_state
        .iter()
        .filter(|(state_type, _)| useful_for_slice_type(state_type, slice_type))
    {
        let mut sorted: Vec<&usize> = req_state.keys().collect();
        sorted.sort();
        for instr_idx in sorted {
            let ReqState { req_state} = &req_state[instr_idx];
            // TODO: this is bad...it's just hacked together to pull `Taken`
            if matches!(state_type, StateType::Taken) {
                assert_eq!(1, req_state.len());
            }

            for val in req_state.iter() {
                let id = match val {
                    StackVal::Arg { gen_param_id, .. } => {
                        // TODO: we need to actually track what the type is!
                        store.alloc(*gen_param_id, DataType::I32)
                    }
                    StackVal::Res { gen_param_id, .. } => {
                        // TODO: we need to actually track what the type is!
                        store.alloc(*gen_param_id, DataType::I32)
                    }
                };

                let var_name = store.name_of(id);
                probe_decls.push_str(&formatdoc!(r#"
                wasm:opcode:*:before /
                    fid == {fid} &&
                    instr_idx == {instr_idx}
                / {{
                    {var_name} = taken;
                }}
                "#));
            }
        }
    }

    let frame_decls = store.flush_decls();
    s.push('\n');
    s.push('\n');
    s.push_str(&indent(&frame_decls, 4));
    s.push('\n');
    s.push_str(&indent(&probe_decls, 4));
    s.push('\n');

    // TODO: handle loops
    s.push_str(&indent(
        &formatdoc!(r#"
        wasm:func:exit /
            fid == {fid}
        / {{
            var cost: i64 = libcall(gen_fuel_path, {fname}, {});
            fuel.consume(cost);
        }}
    "#, store.flush_params()),
        4,
    ));
    s.push('\n');
}

fn indent(s: &str, spaces: usize) -> String {
    let prefix = " ".repeat(spaces);
    s.lines()
        .map(|line| format!("{prefix}{line}\n"))
        .collect()
}

fn useful_for_slice_type(state_type: &StateType, slice_type: &SliceType) -> bool {
    match state_type {
        StateType::Taken => matches!(slice_type, SliceType::Min),
        StateType::Param |
        StateType::Global |
        StateType::Load |
        StateType::Memory |
        StateType::Call |
        StateType::CallIndirect => matches!(slice_type, SliceType::Max),
        StateType::VarCost => true
    }
}

#[derive(Default)]
struct FrameStorage {
    // TODO: make this easier to manage by tracking param slots more procedurally
    // TODO: Make this easier by also tracking DataTypes!
    // name of the frame var to the index in the callback parameters
    slot_to_var: HashMap<u32, FrameVar>,
    curr_id: FrameVarId
}
impl FrameStorage {
    fn alloc(&mut self, slot: u32, ty: DataType) -> FrameVarId {
        let id = self.curr_id;
        self.curr_id += 1;
        self.slot_to_var.insert(
            slot,
            FrameVar {
                id,
                ty
            }
        );

        id
    }
    fn flush_decls(&self) -> String {
        let mut s = String::new();

        let mut sorted: Vec<_> = self.slot_to_var.iter().collect();
        sorted.sort_by_key(|(_, var)| var.id);

        for (_, FrameVar { id, ty }) in sorted {
            s.push_str(&formatdoc!(r#"
            frame var {}: {};
            "#, self.name_of(*id), ty_to_str(ty)));
        }

        s
    }
    fn flush_params(&self) -> String {
        let mut s = "(".to_string();

        let mut sorted: Vec<_> = self.slot_to_var.iter().collect();
        sorted.sort_by_key(|(_, var)| var.id);

        let mut first = true;
        for (_, FrameVar { id, ty }) in sorted {
            if !first {
                s.push_str(", ");
            }
            first = false;

            s.push_str(&self.name_of(*id));
        }
        s.push(')');

        s
    }
    fn name_of(&self, id: FrameVarId) -> String {
        format!("fv{}", id)
    }
}

fn ty_to_str(ty: &DataType) -> &'static str {
    match ty {
        DataType::I8 => "i8",
        DataType::I16 => "i16",
        DataType::I32 => "i32",
        DataType::I64 => "i64",
        DataType::F32 => "f32",
        DataType::F64 => "f64",
        _ => unimplemented!()
    }
}

type FrameVarId = usize;
struct FrameVar {
    id: FrameVarId,
    ty: DataType
}
