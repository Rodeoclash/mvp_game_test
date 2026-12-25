//! The WASM module must instantiate with no host imports. Reads the release
//! artifact, so `just sim-build` has to run first.

const IMPORT_SECTION: u8 = 2;

fn read_leb128(bytes: &[u8], at: &mut usize) -> usize {
    let mut value = 0;
    let mut shift = 0;
    loop {
        let byte = bytes[*at];
        *at += 1;
        value |= usize::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return value;
        }
        shift += 7;
    }
}

fn import_count(wasm: &[u8]) -> usize {
    assert_eq!(&wasm[..8], b"\0asm\x01\0\0\0", "not a WASM module");
    let mut at = 8;
    while at < wasm.len() {
        let id = wasm[at];
        at += 1;
        let size = read_leb128(wasm, &mut at);
        if id == IMPORT_SECTION {
            return read_leb128(wasm, &mut at);
        }
        at += size;
    }
    assert_eq!(at, wasm.len(), "truncated WASM module");
    0
}

#[test]
fn module_has_no_imports() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/target/wasm32-unknown-unknown/release/fps_sim.wasm"
    );
    let wasm = std::fs::read(path)
        .unwrap_or_else(|error| panic!("{path}: {error}; run `just sim-build` first"));
    assert_eq!(import_count(&wasm), 0);
}
