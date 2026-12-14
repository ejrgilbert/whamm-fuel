use crate::codegen::profile::Capture;
use crate::codegen::{GeneratedFunc, InvokeSite, ProfileParam};
use indoc::formatdoc;
use std::collections::{BTreeMap, HashMap};
use wirm::DataType;

const PAD: &str = "    ";

/// Generate the Whamm instrumentation script for one slice variant (max or min).
pub fn codegen(
    init_amt: i64,
    instantiation_cost: i64,
    meta: &HashMap<u32, Vec<GeneratedFunc>>,
) -> String {
    let mut s = String::new();
    preamble(init_amt, instantiation_cost, &mut s);
    probes(&mut s, meta);
    s
}

fn preamble(init_amt: i64, instantiation_cost: i64, s: &mut String) {
    s.push_str(&formatdoc!(
        r#"
    // This is the domain-specific implementation of fuel for the host
    // if it reaches 0, it does whatever it wants to to handle it.
    use fuel;

    // The generated program slice module
    use slice;

    // Initialize the amount of fuel we have
    @init fuel.fill({init_amt});
    "#
    ));
    if instantiation_cost > 0 {
        s.push_str(&format!("@init fuel.consume({instantiation_cost});\n"));
    }
}

/// Generate the probes per generated function
fn probes(s: &mut String, meta: &HashMap<u32, Vec<GeneratedFunc>>) {
    let mut fids: Vec<&u32> = meta.keys().collect();
    fids.sort();
    for fid in fids {
        for gf in meta[fid].iter() {
            s.push_str(&format!(
                "\n// Requested state for (fid:{},fname:{})\n",
                gf.fid, gf.fname
            ));
            s.push_str("{\n");

            // The frame vars to store the requested state
            for p in gf.profile.iter() {
                s.push_str(&format!(
                    "{PAD}frame var {}: {};\n",
                    fv(p.slot),
                    ty_to_str(&p.ty)
                ));
            }
            // The probes that capture the requested state
            for probe in capture_probes(gf).iter().chain(invoke_probes(gf).iter()) {
                s.push('\n');
                s.push_str(&probe.render(1));
            }

            s.push_str("}\n");
        }
    }
}

struct Probe {
    comments: Vec<String>,
    spec: String,
    preds: Vec<String>,
    body: Vec<String>,
}
impl Probe {
    fn render(&self, depth: usize) -> String {
        let pad = PAD.repeat(depth);
        let inner = PAD.repeat(depth + 1);
        let mut s = String::new();
        // render the commends
        for c in &self.comments {
            s.push_str(&format!("{pad}// {c}\n"));
        }
        // render the probe spec
        s.push_str(&format!("{pad}{} /\n", self.spec));
        // render the predicate
        for (i, pred) in self.preds.iter().enumerate() {
            let sep = if i + 1 < self.preds.len() { " &&" } else { "" };
            s.push_str(&format!("{inner}{pred}{sep}\n"));
        }
        s.push_str(&format!("{pad}/ {{\n"));
        // render the body
        for line in &self.body {
            s.push_str(&format!("{inner}{line}\n"));
        }
        s.push_str(&format!("{pad}}}\n"));
        s
    }
}

/// Probes that capture state in frame vars.
fn capture_probes(gf: &GeneratedFunc) -> Vec<Probe> {
    // instr_idx -> (opcode spec name, assignments)
    let mut by_instr: BTreeMap<usize, (String, Vec<String>)> = BTreeMap::new();
    for p in gf.profile.iter() {
        let entry = by_instr.entry(p.instr_idx).or_insert_with(|| {
            (
                format!("{}{}:{}", p.opcode, type_bound(p), mode_of(&p.capture)),
                Vec::new(),
            )
        });
        entry.1.push(format!(
            "{} = {} as {};",
            fv(p.slot),
            p.capture,
            ty_to_str(&p.ty)
        ));
    }

    by_instr
        .into_iter()
        .map(|(instr_idx, (evt, assigns))| Probe {
            comments: vec![],
            spec: format!("wasm:opcode:{evt}"),
            preds: vec![
                format!("fid == {}", gf.fid),
                format!("opidx == {instr_idx}"),
            ],
            body: assigns,
        })
        .collect()
}

/// Probes that invoke the slice function and spend the computed fuel.
fn invoke_probes(gf: &GeneratedFunc) -> Vec<Probe> {
    let args = gf
        .profile
        .iter()
        .map(|p| fv(p.slot))
        .collect::<Vec<_>>()
        .join(", ");

    // The fuel charge, optionally followed by resetting the frame vars for the
    // next pass (loops reuse the frame across iterations).
    let charge = |reset: bool| -> Vec<String> {
        let mut body = vec![
            format!(r#"var cost: i64 = slice.{}({args});"#, gf.fname),
            "fuel.consume(cost);".to_string(),
        ];
        if reset {
            body.extend(
                gf.profile
                    .iter()
                    .map(|p| format!("{} = {};", fv(p.slot), zero(&p.ty))),
            );
        }
        body
    };

    match &gf.invoke {
        InvokeSite::FuncExit => vec![Probe {
            comments: vec![],
            spec: "wasm:func:exit".to_string(),
            preds: vec![format!("fid == {}", gf.fid)],
            body: charge(false),
        }],
        InvokeSite::Loop {
            header,
            back_edges,
            exits,
        } => {
            // A loop slice models one iteration: each back-edge branch charges the
            // iteration it loops back on; the exiting iteration is flushed at its
            // exit(s).
            let mut probes = Vec::new();
            for be in back_edges {
                let comment =
                    format!("per-iteration fuel for the loop at instr {header} (back-edge at instr {})", be.instr);
                if be.targets.is_empty() {
                    // `br`/`br_if`: the `:taken` mode fires exactly on the back-edge.
                    probes.push(Probe {
                        comments: vec![comment],
                        spec: format!("wasm:opcode:{}:taken", be.op),
                        preds: vec![
                            format!("fid == {}", gf.fid),
                            format!("opidx == {}", be.instr),
                        ],
                        body: charge(true),
                    });
                } else {
                    // `br_table` always branches, so pin down the target slot(s) that
                    // re-enter the loop via the `target` predicate.
                    for target in &be.targets {
                        probes.push(Probe {
                            comments: vec![comment.clone()],
                            spec: "wasm:opcode:br_table:before".to_string(),
                            preds: vec![
                                format!("fid == {}", gf.fid),
                                format!("opidx == {}", be.instr),
                                format!("target == {target}"),
                            ],
                            body: charge(true),
                        });
                    }
                }
            }
            for exit in exits {
                probes.push(Probe {
                    comments: vec!["final (exiting) iteration flush".to_string()],
                    spec: "wasm:opcode:*:before".to_string(),
                    preds: vec![format!("fid == {}", gf.fid), format!("opidx == {exit}")],
                    body: charge(true),
                });
            }
            probes
        }
    }
}

fn fv(slot: u32) -> String {
    format!("fv{slot}")
}

/// The reset literal for a frame var of this type.
fn zero(ty: &DataType) -> &'static str {
    match ty {
        DataType::F32 | DataType::F64 => "0.0",
        _ => "0",
    }
}

pub(crate) fn type_bound(p: &ProfileParam) -> String {
    if let Capture::Res(i) = &p.capture {
        format!("(res{}: {})", i, ty_to_str(&p.ty))
    } else {
        "".to_string()
    }
}
pub fn mode_of(p: &Capture) -> &'static str {
    match p {
        Capture::Arg(_) | Capture::Taken | Capture::Target => "before",
        Capture::Res(_) => "after",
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
        _ => unimplemented!(),
    }
}
