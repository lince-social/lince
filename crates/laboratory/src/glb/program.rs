//! Emit two ordinary WebAssembly 1.0 exports in the import-free i32 subset.
//! No source bytes are spliced into code. Page zero holds parameters and
//! the expanded triangle list. The remaining pages map the read-only GLB.
use lince_worker::guest::PAGE;

pub const OUTPUT: usize = 64;
const INPUT: u32 = PAGE as u32;

fn unsigned(bytes: &mut Vec<u8>, mut n: u32) {
    while n >= 128 {
        bytes.push((n as u8) | 128);
        n >>= 7;
    }
    bytes.push(n as u8);
}
fn section(module: &mut Vec<u8>, id: u8, bytes: &[u8]) {
    module.push(id);
    unsigned(module, bytes.len() as u32);
    module.extend_from_slice(bytes);
}

struct Code(Vec<u8>);
impl Code {
    fn new() -> Self {
        Self(vec![1, 4, 0x7f])
    } // four i32 locals
    fn bytes(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }
    fn constant(&mut self, n: u32) {
        // Positive signed LEB128, including a final sign bit.
        self.0.push(0x41);
        let mut n = n;
        while n >= 64 {
            self.0.push((n as u8) | 128);
            n >>= 7;
        }
        self.0.push(n as u8);
    }
    fn word(&mut self, at: u32) {
        self.constant(at);
        self.bytes(&[0x28, 2, 0]); // i32.load
    }
    fn require(&mut self, condition: impl FnOnce(&mut Self)) {
        self.bytes(&[0x02, 0x40]); // block
        condition(self);
        self.bytes(&[0x0d, 0, 0x00, 0x0b]); // br_if 0 / unreachable / end
    }
    fn module(mut self, size: usize) -> Vec<u8> {
        let mut module = b"\0asm\x01\0\0\0".to_vec();
        section(&mut module, 1, &[1, 0x60, 0, 1, 0x7f]);
        section(&mut module, 3, &[1, 0]);
        let mut mem = vec![1, 0];
        unsigned(&mut mem, 1 + (size as u64).div_ceil(PAGE) as u32);
        section(&mut module, 5, &mem);
        section(&mut module, 7, &[1, 4, b'm', b'a', b'i', b'n', 0, 0]);
        self.bytes(&[0x0b]);
        let mut code = vec![1];
        unsigned(&mut code, self.0.len() as u32);
        code.extend(self.0);
        section(&mut module, 10, &code);
        module
    }
}

/// Input length in word 0. Return the start of BIN data, relative to the GLB.
pub fn container(size: usize) -> Vec<u8> {
    let mut c = Code::new();
    for (offset, n) in [(0, 0x46546c67), (4, 2), (16, 0x4e4f534a)] {
        c.require(|b| {
            b.word(INPUT + offset);
            b.constant(n);
            b.bytes(&[0x46]);
        });
    }
    c.require(|b| {
        b.word(INPUT + 8);
        b.word(0);
        b.bytes(&[0x46]);
    });
    c.word(INPUT + 12);
    c.bytes(&[0x21, 0]); // JSON length
    c.require(|b| {
        b.bytes(&[0x20, 0]);
        b.constant(1_048_577);
        b.bytes(&[0x49]);
    });
    c.require(|b| {
        b.bytes(&[0x20, 0]);
        b.constant(3);
        b.bytes(&[0x71, 0x45]);
    });
    c.constant(INPUT + 20);
    c.bytes(&[0x20, 0, 0x6a, 0x21, 1]); // BIN header
    c.require(|b| {
        b.bytes(&[0x20, 1, 0x28, 2, 4]);
        b.constant(0x004e4942);
        b.bytes(&[0x46]);
    });
    c.bytes(&[0x20, 1, 0x28, 2, 0, 0x21, 2]); // BIN length
    c.require(|b| {
        b.bytes(&[0x20, 2]);
        b.word(0);
        b.bytes(&[0x49]);
    });
    c.require(|b| {
        b.bytes(&[0x20, 2]);
        b.constant(3);
        b.bytes(&[0x71, 0x45]);
    });
    c.constant(28);
    c.bytes(&[0x20, 0, 0x6a, 0x21, 3]);
    c.require(|b| {
        b.bytes(&[0x20, 3, 0x20, 2, 0x6a]);
        b.word(0);
        b.bytes(&[0x46]);
    });
    c.bytes(&[0x20, 3]);
    c.module(size)
}

/// Word parameters are index start, vertex start, position stride, number of
/// source positions and number of corners. Guest resolves each little-endian
/// index, rejects non-finite positions, and emits packed triangle corners.
pub fn triangles(size: usize, index_width: u32) -> Vec<u8> {
    let mut c = Code::new();
    c.bytes(&[0x02, 0x40, 0x03, 0x40]); // block / loop
    c.bytes(&[0x20, 0]);
    c.word(16);
    c.bytes(&[0x46, 0x0d, 1]);
    if index_width == 0 {
        c.bytes(&[0x20, 0]);
    } else {
        c.word(0);
        c.bytes(&[0x20, 0]);
        c.constant(index_width);
        c.bytes(&[0x6c, 0x6a]);
        c.bytes(&[
            match index_width {
                1 => 0x2d,
                2 => 0x2f,
                _ => 0x28,
            },
            0,
            0,
        ]);
    }
    c.bytes(&[0x21, 1]);
    c.require(|b| {
        b.bytes(&[0x20, 1]);
        b.word(12);
        b.bytes(&[0x49]);
    }); // index < positions
    c.word(4);
    c.bytes(&[0x20, 1]);
    c.word(8);
    c.bytes(&[0x6c, 0x6a, 0x21, 2]); // source
    for channel in [0, 4, 8] {
        c.bytes(&[0x20, 2, 0x28, 0, channel, 0x21, 3]);
        c.require(|b| {
            b.bytes(&[0x20, 3]);
            b.constant(0x7f800000);
            b.bytes(&[0x71]);
            b.constant(0x7f800000);
            b.bytes(&[0x47]);
        });
        c.constant(OUTPUT as u32);
        c.bytes(&[0x20, 0]);
        c.constant(12);
        c.bytes(&[0x6c, 0x6a, 0x20, 3, 0x36, 2, channel]);
    }
    c.bytes(&[
        0x20, 0, 0x41, 1, 0x6a, 0x21, 0, 0x0c, 0, 0x0b, 0x0b, 0x20, 0,
    ]);
    c.module(size)
}
