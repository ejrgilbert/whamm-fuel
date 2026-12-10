//! End-to-end fuel harness.
//!
//! For each test program we:
//!   1. generate program slices and whamm scripts,
//!   2. instrument the program with the whamm script,
//!   3. run the instrumented module on wasmtime to read fuel consumed,
//!   4. run original program under wasmtime's fuel metering.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use anyhow::{anyhow, Context, Result};
use termcolor::{ColorSpec, WriteColor};

use whamm_fuel::config::FuelConfig;
use whamm_fuel::run::do_analysis;

use whamm::api::instrument::{instrument_with_rewriting, UserLibs};
use whamm::api::WHAMM_CORE_LIB_BYTES;

const BASE_IN: &str = "tests/programs";
const BASE_OUT: &str = "output/tests/";
const FUEL_TARGET_DIR: &str = "target/e2e-fuel";
const FUEL_BUDGET: i64 = 1_000_000;

#[derive(Clone, Copy)]
enum Variant {
    Min,
    Max,
}
impl Variant {
    fn as_str(self) -> &'static str {
        match self {
            Variant::Min => "min",
            Variant::Max => "max",
        }
    }
}

#[test]
fn handwritten() {
    let programs = list_files(Path::new(&format!("{BASE_IN}/handwritten")), "wasm");
    assert!(programs.len() > 0);
    run_all(&programs);
}

fn list_files(dir: &Path, ext: &str) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().map_or(false, |e| e == ext))
        .collect()
}

fn file_stem(path: &Path) -> String {
    path.file_stem().unwrap().to_str().unwrap().to_owned()
}

fn run_all(programs: &[PathBuf]) {
    let fuel_wasm = ensure_fuel_built().expect("failed to build fuel-lib wasm");
    for program in programs.iter() {
        run_program(program, fuel_wasm.clone());
    }
}

/// Drive the whole pipeline for one program over both slice variants.
fn run_program(program_path: &PathBuf, fuel_wasm: Vec<u8>) {
    let program = fs::read(program_path)
        .unwrap_or_else(|e| panic!("could not read program `{}`: {e}", program_path.display()));

    // Ground truth: wasmtime's own fuel metering on the uninstrumented program.
    let native = wasmtime_native_fuel(&program)
        .unwrap_or_else(|e| panic!("wasmtime native fuel run failed for `{}`: {e:?}", program_path.display()));
    println!("[e2e] {}: wasmtime native fuel = {native}", program_path.display());

    // (Re)generate the slices + scripts for this program.
    generate_slices(program_path).unwrap_or_else(|e| panic!("analysis failed for `{}`: {e:?}", program_path.display()));

    // Every variant must instrument, run, AND agree with wasmtime's own fuel metering.
    let native = native as i64;
    let mut failures = Vec::new();
    for variant in [Variant::Min, Variant::Max] {
        let v = variant.as_str();
        let name = file_stem(program_path);
        match run_variant(&name, variant, &program, &fuel_wasm) {
            Ok(computed) => {
                let verdict = if computed == native { "OK" } else { "MISMATCH" };
                println!(
                    "[e2e] {}/{v}: whamm-fuel = {computed}, wasmtime = {native} [{verdict}]",
                    program_path.display()
                );
                if computed != native {
                    failures.push(format!(
                        "{}/{v}: whamm-fuel={computed} != wasmtime={native}",
                        program_path.display()
                    ));
                }
            }
            Err(e) => {
                println!("[e2e] {}/{v}: SKIPPED (could not instrument/run): {e}", program_path.display());
                failures.push(format!("{}/{v}: could not instrument/run: {e}", program_path.display()));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "e2e failed for:\n  {}",
        failures.join("\n  ")
    );
}

/// Instrument + run one variant, returning the fuel the slice computed.
fn run_variant(name: &str, variant: Variant, program: &[u8], fuel_wasm: &[u8]) -> Result<i64> {
    let stem = format!("{BASE_OUT}{name}-{}", variant.as_str());
    let slice_wasm = fs::read(format!("{stem}.wasm"))
        .with_context(|| format!("missing generated slice wasm `{stem}.wasm`"))?;
    let script = fs::read(format!("{stem}.mm"))
        .with_context(|| format!("missing generated script `{stem}.mm`"))?;

    let instrumented = instrument(program, &script, &slice_wasm, fuel_wasm)?;
    run_instrumented(&instrumented, &slice_wasm, fuel_wasm)
}

/// Build + cache the `fuel.wasm` bytes, compiling the `fuel` lib to
/// `wasm32-wasip1` once per test binary invocation.
fn ensure_fuel_built() -> Result<Vec<u8>> {
    static FUEL: OnceLock<Vec<u8>> = OnceLock::new();
    let bytes = FUEL.get_or_init(|| {
        let status = Command::new(env!("CARGO"))
            .args([
                "build",
                "--release",
                "--target",
                "wasm32-wasip1",
                "-p",
                "fuel",
                "--target-dir",
                FUEL_TARGET_DIR,
            ])
            .status()
            .expect("failed to spawn `cargo build` for fuel-lib");
        assert!(status.success(), "`cargo build -p fuel` failed");
        let path = format!("{FUEL_TARGET_DIR}/wasm32-wasip1/release/fuel.wasm");
        fs::read(&path).unwrap_or_else(|e| panic!("could not read {path}: {e}"))
    });
    Ok(bytes.clone())
}

fn generate_slices(program_path: &PathBuf) -> Result<()> {
    let name = file_stem(program_path);
    fs::create_dir_all(BASE_OUT)?;
    let bytes = fs::read(program_path)?;
    let mut sink = NullSink;
    do_analysis(
        &mut sink,
        &bytes,
        &FuelConfig {
            app: program_path.clone(),
            fuel: FUEL_BUDGET,
            out_path: BASE_OUT.parse()?,
            max: format!("{name}-max"),
            min: format!("{name}-min"),
            ..Default::default()
        },
    )
}

/// Instrument with whamm
fn instrument(
    program: &[u8],
    script: &[u8],
    slice_wasm: &[u8],
    fuel_wasm: &[u8],
) -> Result<Vec<u8>> {
    let mut user_libs: UserLibs = HashMap::new();
    user_libs.insert("fuel".to_string(), (None, fuel_wasm.to_vec()));
    user_libs.insert("slice".to_string(), (None, slice_wasm.to_vec()));

    match instrument_with_rewriting(program.to_vec(), script.to_vec(), user_libs, None, None) {
        Ok(instrumented) => {
            if instrumented.diagnostics.has_errors() {
                Err(anyhow!(
                    "whamm reported errors:\n{}",
                    instrumented.diagnostics.render(false)
                ))
            } else {
                Ok(instrumented.module)
            }
        }
        Err(diagnostics) => Err(anyhow!(
            "whamm instrumentation failed:\n{}",
            diagnostics.render(false)
        )),
    }
}

// ---------------------------------------------------------------------------
// wasmtime runners
// ---------------------------------------------------------------------------

fn instrumented_engine() -> Result<wasmtime::Engine> {
    let mut config = wasmtime::Config::new();
    config
        .wasm_threads(true)
        .wasm_custom_page_sizes(true)
        .wasm_function_references(true)
        .wasm_gc(true)
        .wasm_exceptions(true);
    Ok(wasmtime::Engine::new(&config)?)
}

/// Run the instrumented module and return the fuel it computed
fn run_instrumented(instrumented: &[u8], slice_wasm: &[u8], fuel_wasm: &[u8]) -> Result<i64> {
    use wasmtime::{Extern, Linker, Module, Store};
    use wasmtime_wasi::WasiCtx;

    let engine = instrumented_engine()?;
    let wasi = WasiCtx::builder()
        .inherit_stdio()
        .inherit_args()
        .inherit_env()
        .build_p1();
    let mut store = Store::new(&engine, wasi);

    let mut linker: Linker<wasmtime_wasi::p1::WasiP1Ctx> = Linker::new(&engine);
    wasmtime_wasi::p1::add_to_linker_sync(&mut linker, |ctx| ctx)?;

    // Preload the libraries the instrumented app imports. `whamm_core` must be
    // the same bytes the instrumentation was built against (the embedded core).
    for (modname, bytes) in [
        ("whamm_core", WHAMM_CORE_LIB_BYTES),
        ("slice", slice_wasm),
        ("fuel", fuel_wasm),
    ] {
        let module = Module::new(&engine, bytes)
            .map_err(|e| anyhow!("failed to load preload module `{modname}`: {e}"))?;
        linker
            .module(&mut store, modname, &module)
            .map_err(|e| anyhow!("failed to link preload module `{modname}`: {e}"))?;
    }

    let app = Module::new(&engine, instrumented)
        .map_err(|e| anyhow!("failed to load instrumented app: {e}"))?;
    let instance = linker.instantiate(&mut store, &app)?;

    let start = instance
        .get_typed_func::<(), ()>(&mut store, "_start")
        .map_err(|e| anyhow!("instrumented app has no `_start`: {e}"))?;
    match start.call(&mut store, ()) {
        Ok(()) => {}
        Err(e) => match e.downcast_ref::<wasmtime_wasi::I32Exit>() {
            Some(wasmtime_wasi::I32Exit(0)) => {}
            _ => return Err(anyhow!("instrumented `_start` trapped: {e:?}")),
        },
    }

    // Read remaining fuel from the (shared) fuel module instance; consumed is
    // what we filled minus what's left.
    let remaining = match linker.get(&mut store, "fuel", "remaining") {
        Ok(Extern::Func(f)) => f,
        Ok(_) => return Err(anyhow!("`fuel::remaining` is not a function")),
        Err(e) => return Err(anyhow!("fuel lib is missing a `remaining` export: {e}")),
    };
    let remaining = remaining
        .typed::<(), i64>(&store)
        .map_err(|e| anyhow!("`fuel::remaining` has unexpected type: {e}"))?
        .call(&mut store, ())
        .map_err(|e| anyhow!("calling `fuel::remaining` trapped: {e}"))?;
    Ok(FUEL_BUDGET - remaining)
}

/// Run the ORIGINAL program under wasmtime's built-in fuel metering and return
/// the fuel consumed.
fn wasmtime_native_fuel(program: &[u8]) -> Result<u64> {
    use wasmtime::{Config, Engine, Linker, Module, Store};
    use wasmtime_wasi::WasiCtx;

    let mut config = Config::new();
    config.consume_fuel(true);
    let engine = Engine::new(&config)?;

    let wasi = WasiCtx::builder()
        .inherit_stdio()
        .inherit_args()
        .inherit_env()
        .build_p1();
    let mut store = Store::new(&engine, wasi);
    store.set_fuel(FUEL_BUDGET as u64)?;

    let mut linker: Linker<wasmtime_wasi::p1::WasiP1Ctx> = Linker::new(&engine);
    wasmtime_wasi::p1::add_to_linker_sync(&mut linker, |ctx| ctx)?;

    let module = Module::new(&engine, program)
        .map_err(|e| anyhow!("failed to load original program: {e}"))?;
    let instance = linker.instantiate(&mut store, &module)?;
    let start = instance
        .get_typed_func::<(), ()>(&mut store, "_start")
        .map_err(|e| anyhow!("original program has no `_start`: {e}"))?;
    match start.call(&mut store, ()) {
        Ok(()) => {}
        Err(e) => match e.downcast_ref::<wasmtime_wasi::I32Exit>() {
            Some(wasmtime_wasi::I32Exit(0)) => {}
            _ => return Err(anyhow!("original `_start` trapped: {e:?}")),
        },
    }

    let remaining = store.get_fuel()?;
    Ok(FUEL_BUDGET as u64 - remaining)
}

struct NullSink;
impl std::io::Write for NullSink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl WriteColor for NullSink {
    fn supports_color(&self) -> bool {
        false
    }
    fn set_color(&mut self, _spec: &ColorSpec) -> std::io::Result<()> {
        Ok(())
    }
    fn reset(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
