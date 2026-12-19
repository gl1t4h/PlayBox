//! RSX shader container parsing and GLSL translation.
//!
//! PS3 shaders are compiled by Sony's Cg compiler into CgBinaryProgram blobs
//! (profiles 7003 `sce_vp_rsx` vertex and 7004 `sce_fp_rsx` fragment). Each
//! blob has a 32-byte big-endian header, a profile-specific domain header and
//! RSX/NV47 microcode: 16-byte instructions made of four 32-bit words, plus an
//! embedded 16-byte constant after instructions that read a constant source.
//!
//! The layouts follow public documentation and RPCS3's `CgBinaryProgram.h`,
//! `RSXVertexProgram.h` and `RSXFragmentProgram.h`. The translator decodes the
//! documented subset below and emits GLSL 330 source. Anything outside the
//! subset fails loudly with the opcode name and instruction index; nothing is
//! silently dropped.
//!
//! Vertex program subset: NOP, MOV, MUL, ADD, MAD, DP3, DPH, DP4, DST, MIN,
//! MAX, SLT, SGE, FRC, FLR, SEQ, SFL, SGT, SLE, SNE, STR, SSG (vector) and
//! NOP, MOV, RCP, RCC, RSQ, EXP, LOG, LG2, EX2, SIN, COS (scalar), with
//! swizzles, negate, abs, write masks, saturate and static constants < 468.
//! Outputs are the 22 registers `o[0..21]`; each is initialized to
//! `vec4(0, 0, 0, 1)` before the program runs (like RPCS3). Not supported:
//! ARL, TXL, LIT, branches/calls/stack ops, relative constant addressing
//! (`index_const`), condition-code registers (`cond_test_enable` with
//! `cond != 7`, or any instruction with `cond_update`), and source register
//! type 0.
//!
//! Fragment program subset: NOP, MOV, MUL, ADD, MAD, DP3, DP4, DST, MIN, MAX,
//! SLT, SGE, SLE, SGT, SNE, SEQ, FRC, FLR, RCP, RSQ, EX2, LG2, LRP, STR, SFL,
//! COS, SIN, DP2, DIV with swizzles, negate, abs, write masks, scale, saturate,
//! precision clamps and inline 4-lane constants. Destination precision clamps
//! and source precision modifiers use GLSL helpers that mirror RPCS3's
//! FragmentProgramDecompiler: `_pb_precision_clamp` flushes NaNs, -0 and
//! denormals to +0 before clamping (FIXED12 -2..2, FIXED9 -1..1, SATURATE
//! 0..1), `_pb_f16_quantize` is the HALF source modifier, and
//! `_pb_f16_32_clamp` is the HALF destination clamp (flushes denormals and
//! maps |x| >= 65536 to signed infinity). MIN, MAX, FRC, LG2, COS and SIN
//! are exempt from the destination clamp, like RPCS3. Not supported: texture
//! fetches (TEX/TXP/TXD/TXB/TXL), KIL (or a non-zero pixel-kill header flag),
//! depth replacement (non-zero depth_replace), packs/unpacks, derivatives,
//! flow control (IF/LOOP/REP/BRK/CAL/RET), fp16 registers, condition-code
//! registers, partial `exec_if` predication, indexed attribute reads and
//! perspective-corrected texture coordinates.
//!
//! Simplifications (documented so the host renderer knows): fragment input
//! COL0/COL1 are clamped to [0, 1] on read, other inputs are passed through;
//! texcoord 2D/point-sprite masks depend on RSX state that is not part of the
//! CgBinaryProgram and are not applied; the output is GLSL text for a future
//! host renderer, this module does not compile or draw with it.

use crate::{Error, Result};
use std::collections::BTreeSet;

pub const CG_PROFILE_VERTEX: u32 = 7003;
pub const CG_PROFILE_FRAGMENT: u32 = 7004;
/// Vertex program constants c[0..468] exist; higher static indices read as 0.
pub const VP_MAX_CONSTANTS: u16 = 468;
/// Number of vertex program output registers (o[0]..o[21]).
pub const VP_MAX_OUTPUTS: usize = 22;
/// Fragment program f32 registers R0-R47.
pub const FP_MAX_REGISTERS: usize = 48;
const MAX_UCODE_BYTES: usize = 1024 * 1024;
const MAX_INSTRUCTIONS: u32 = 1024;

const VP_VEC_NAMES: [&str; 26] = [
    "NOP", "MOV", "MUL", "ADD", "MAD", "DP3", "DPH", "DP4", "DST", "MIN", "MAX", "SLT", "SGE",
    "ARL", "FRC", "FLR", "SEQ", "SFL", "SGT", "SLE", "SNE", "STR", "SSG", "NULL", "NULL", "TXL",
];
const VP_SCA_NAMES: [&str; 21] = [
    "NOP", "MOV", "RCP", "RCC", "RSQ", "EXP", "LOG", "LIT", "BRA", "BRI", "CAL", "CLI", "RET",
    "LG2", "EX2", "SIN", "COS", "BRB", "CLB", "PSH", "POP",
];
const FP_OP_NAMES: [&str; 70] = [
    "NOP", "MOV", "MUL", "ADD", "MAD", "DP3", "DP4", "DST", "MIN", "MAX", "SLT", "SGE", "SLE",
    "SGT", "SNE", "SEQ", "FRC", "FLR", "KIL", "PK4", "UP4", "DDX", "DDY", "TEX", "TXP", "TXD",
    "RCP", "RSQ", "EX2", "LG2", "LIT", "LRP", "STR", "SFL", "COS", "SIN", "PK2", "UP2", "POW",
    "PKB", "UPB", "PK16", "UP16", "BEM", "PKG", "UPG", "DP2A", "TXL", "NULL", "TXB", "NULL",
    "TEXBEM", "TXPBEM", "BEMLUM", "REFL", "TIMESWTEX", "DP2", "NRM", "DIV", "DIVSQ", "LIF",
    "FENCT", "FENCB", "NULL", "BRK", "CAL", "IFE", "LOOP", "REP", "RET",
];
/// Fragment program input attribute names indexed by `dst.src_attr_reg_num`.
pub const FP_INPUT_NAMES: [&str; 15] = [
    "WPOS", "COL0", "COL1", "FOGC", "TEX0", "TEX1", "TEX2", "TEX3", "TEX4", "TEX5", "TEX6",
    "TEX7", "TEX8", "TEX9", "SSA",
];

fn be32(data: &[u8], off: usize) -> Result<u32> {
    let b = data
        .get(off..off + 4)
        .ok_or_else(|| Error::Format(format!("read past end of shader data at {off:#x}")))?;
    Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShaderKind {
    Vertex,
    Fragment,
}

impl ShaderKind {
    pub fn name(self) -> &'static str {
        match self {
            ShaderKind::Vertex => "vertex",
            ShaderKind::Fragment => "fragment",
        }
    }

    /// Short prefix used for cache file names (`vp-<sha256>.glsl`).
    pub fn short(self) -> &'static str {
        match self {
            ShaderKind::Vertex => "vp",
            ShaderKind::Fragment => "fp",
        }
    }
}

/// A parsed CgBinaryProgram blob.
#[derive(Debug, Clone)]
pub struct CgShader {
    pub kind: ShaderKind,
    pub binary_format_revision: u32,
    pub total_size: u32,
    pub parameter_count: u32,
    pub instruction_count: u32,
    pub register_count: u32,
    pub attribute_input_mask: u32,
    pub attribute_output_mask: u32,
    pub user_clip_mask: u32,
    pub output_from_h0: bool,
    pub depth_replace: u8,
    pub pixel_kill: u8,
    pub ucode: Vec<u8>,
}

/// GLSL translation result.
#[derive(Debug, Clone)]
pub struct TranslatedShader {
    pub kind: ShaderKind,
    pub glsl: String,
    pub instructions: usize,
}

fn op_name(names: &[&'static str], op: u8) -> &'static str {
    names.get(op as usize).copied().unwrap_or("unknown")
}

fn swizzle_suffix(swz: [u8; 4]) -> String {
    if swz == [0, 1, 2, 3] {
        String::new()
    } else {
        const F: [char; 4] = ['x', 'y', 'z', 'w'];
        let mut s = String::from(".");
        for c in swz {
            s.push(F[(c & 3) as usize]);
        }
        s
    }
}

fn mask_suffix(mask: u8) -> String {
    if mask == 0xF {
        return String::new();
    }
    let mut s = String::from(".");
    for (i, c) in ['x', 'y', 'z', 'w'].iter().enumerate() {
        if mask & (1 << i) != 0 {
            s.push(*c);
        }
    }
    s
}

fn mask_rhs(expr: &str, mask: u8) -> String {
    // Every expression this module emits is a primary, call or parenthesized
    // expression, so a trailing swizzle applies to the whole result.
    format!("{expr}{}", mask_suffix(mask))
}

fn glsl_f32(v: f32) -> String {
    if !v.is_finite() {
        return format!("uintBitsToFloat(0x{:08x}u)", v.to_bits());
    }
    let s = format!("{v:?}");
    if s.contains('.') || s.contains('e') || s.contains('E') {
        s
    } else {
        format!("{s}.0")
    }
}

/// GLSL helper functions emitted on demand for fragment precision handling.
/// The bodies mirror RPCS3's FragmentProgramDecompiler GLSL (non-native fp16)
/// functions so the translated shader keeps the RSX clamp behavior.
#[derive(Default)]
struct FpHelpers {
    precision_clamp: bool,
    f16_quantize: bool,
    f16_32_clamp: bool,
}

impl FpHelpers {
    fn defs(&self) -> String {
        let mut s = String::new();
        if self.precision_clamp {
            s.push_str(concat!(
                "vec4 _pb_precision_clamp(vec4 x, float lo, float hi) {\n",
                "    uvec4 m = floatBitsToUint(x) & 0x7fffffffu;\n",
                "    vec4 v = mix(x, vec4(0.0), greaterThan(m - 0x00800000u, uvec4(0x7f000000u)));\n",
                "    return clamp(v, lo, hi);\n",
                "}\n",
            ));
        }
        if self.f16_quantize {
            s.push_str(concat!(
                "vec4 _pb_f16_quantize(vec4 val) {\n",
                "    uvec4 raw = floatBitsToUint(val);\n",
                "    vec4 normal = uintBitsToFloat(raw & 0xffffe000u);\n",
                "    vec4 truncated = trunc(normal * 16777216.0) * (1.0 / 16777216.0);\n",
                "    vec4 inf4 = val * 1e35;\n",
                "    bvec4 ovf = greaterThanEqual(raw & 0x7fffffffu, uvec4(0x47800000u));\n",
                "    return mix(truncated, inf4, ovf);\n",
                "}\n",
            ));
        }
        if self.f16_32_clamp {
            s.push_str(concat!(
                "vec4 _pb_f16_32_clamp(vec4 val) {\n",
                "    uvec4 raw = floatBitsToUint(val);\n",
                "    vec4 flushed = mix(val, vec4(0.0), equal(raw & 0x7f800000u, uvec4(0u)));\n",
                "    bvec4 ovf = greaterThanEqual(abs(val), vec4(65536.0));\n",
                "    vec4 inf4 = val * 1e35;\n",
                "    return mix(flushed, inf4, ovf);\n",
                "}\n",
            ));
        }
        s
    }
}

/// Apply a source precision modifier (1 HALF, 2 FIXED12, 3 FIXED9).
fn fp_source_clamp(expr: String, pm: u8, helpers: &mut FpHelpers) -> String {
    match pm {
        1 => {
            helpers.f16_quantize = true;
            format!("_pb_f16_quantize({expr})")
        }
        2 => {
            helpers.precision_clamp = true;
            format!("_pb_precision_clamp({expr}, -2.0, 2.0)")
        }
        3 => {
            helpers.precision_clamp = true;
            format!("_pb_precision_clamp({expr}, -1.0, 1.0)")
        }
        _ => expr,
    }
}

/// Apply the destination precision clamp (1 HALF, 2 FIXED12, 3 FIXED9).
fn fp_dest_clamp(expr: String, prec: u8, helpers: &mut FpHelpers) -> String {
    match prec {
        1 => {
            helpers.f16_32_clamp = true;
            format!("_pb_f16_32_clamp({expr})")
        }
        2 => {
            helpers.precision_clamp = true;
            format!("_pb_precision_clamp({expr}, -2.0, 2.0)")
        }
        3 => {
            helpers.precision_clamp = true;
            format!("_pb_precision_clamp({expr}, -1.0, 1.0)")
        }
        _ => expr,
    }
}

// ---------------------------------------------------------------------------
// CgBinaryProgram container
// ---------------------------------------------------------------------------

/// Parse one big-endian CgBinaryProgram starting at `data[0]`.
pub fn parse_cg_binary(data: &[u8]) -> Result<CgShader> {
    if data.len() < 32 {
        return Err(Error::Format(format!(
            "CgBinaryProgram truncated: {} bytes, need 32 for the header",
            data.len()
        )));
    }
    let profile = be32(data, 0)?;
    let kind = match profile {
        CG_PROFILE_VERTEX => ShaderKind::Vertex,
        CG_PROFILE_FRAGMENT => ShaderKind::Fragment,
        other => {
            return Err(Error::Format(format!(
                "not a PS3 CgBinaryProgram: profile {other} (expected 7003 sce_vp_rsx or 7004 sce_fp_rsx)"
            )))
        }
    };
    let binary_format_revision = be32(data, 4)?;
    let total_size = be32(data, 8)?;
    let parameter_count = be32(data, 12)?;
    let parameter_array = be32(data, 16)?;
    let program = be32(data, 20)?;
    let ucode_size = be32(data, 24)?;
    let ucode_offset = be32(data, 28)?;
    if (total_size as usize) < 32 || (total_size as usize) > data.len() {
        return Err(Error::Format(format!(
            "CgBinaryProgram totalSize {total_size} does not fit the {} available bytes (min 32)",
            data.len()
        )));
    }
    let total = total_size as usize;
    if parameter_count > 1024 {
        return Err(Error::Format(format!(
            "CgBinaryProgram parameterCount {parameter_count} is out of range"
        )));
    }
    let param_end = parameter_array as u64 + parameter_count as u64 * 48;
    if parameter_array < 32 || param_end > total_size as u64 {
        return Err(Error::Format(format!(
            "CgBinaryProgram parameter table at {parameter_array:#x} x {parameter_count} (48 bytes each) exceeds totalSize {total_size:#x}"
        )));
    }
    if program < 32 || program % 4 != 0 || program as u64 + 24 > total_size as u64 {
        return Err(Error::Format(format!(
            "CgBinaryProgram program header at {program:#x} (24 bytes) does not fit totalSize {total_size:#x}"
        )));
    }
    if ucode_size == 0
        || ucode_size % 16 != 0
        || ucode_size as usize > MAX_UCODE_BYTES
    {
        return Err(Error::Format(format!(
            "CgBinaryProgram ucodeSize {ucode_size} is invalid (must be a non-zero multiple of 16 up to {MAX_UCODE_BYTES})"
        )));
    }
    if ucode_offset < 32
        || ucode_offset % 4 != 0
        || ucode_offset as u64 + ucode_size as u64 > total_size as u64
    {
        return Err(Error::Format(format!(
            "CgBinaryProgram ucode at {ucode_offset:#x}+{ucode_size:#x} does not fit totalSize {total_size:#x}"
        )));
    }
    let p = program as usize;
    let (instruction_count, register_count, attribute_input_mask, attribute_output_mask, user_clip_mask, output_from_h0, depth_replace, pixel_kill) =
        match kind {
            ShaderKind::Vertex => (
                be32(data, p)?,
                be32(data, p + 8)?,
                be32(data, p + 12)?,
                be32(data, p + 16)?,
                be32(data, p + 20)?,
                false,
                0u8,
                0u8,
            ),
            ShaderKind::Fragment => (
                be32(data, p)?,
                data[p + 18] as u32,
                0u32,
                0u32,
                0u32,
                data[p + 19] != 0,
                data[p + 20],
                data[p + 21],
            ),
        };
    if instruction_count == 0 || instruction_count > MAX_INSTRUCTIONS {
        return Err(Error::Format(format!(
            "CgBinaryProgram instructionCount {instruction_count} is out of range (1..={MAX_INSTRUCTIONS})"
        )));
    }
    let ucode_start = ucode_offset as usize;
    let ucode_end = ucode_start + ucode_size as usize;
    if ucode_end > total || ucode_start > data.len() {
        return Err(Error::Format(
            "CgBinaryProgram ucode range is outside the data".into(),
        ));
    }
    Ok(CgShader {
        kind,
        binary_format_revision,
        total_size,
        parameter_count,
        instruction_count,
        register_count,
        attribute_input_mask,
        attribute_output_mask,
        user_clip_mask,
        output_from_h0,
        depth_replace,
        pixel_kill,
        ucode: data[ucode_start..ucode_end].to_vec(),
    })
}

/// One CgBinaryProgram found inside a larger file.
#[derive(Debug, Clone)]
pub struct ScannedCg {
    pub offset: usize,
    pub shader: CgShader,
}

/// Find all valid CgBinaryProgram blobs in `data` by their big-endian profile
/// magic (`00 00 1b 5b` for 7003, `00 00 1b 5c` for 7004). A candidate that
/// fails header validation is skipped; the scan is not a validator for the
/// rest of the file.
pub fn scan_cg_binaries(data: &[u8]) -> Vec<ScannedCg> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 4 <= data.len() {
        let is_magic = data[i] == 0
            && data[i + 1] == 0
            && data[i + 2] == 0x1b
            && (data[i + 3] == 0x5b || data[i + 3] == 0x5c);
        if is_magic {
            if let Ok(shader) = parse_cg_binary(&data[i..]) {
                let advance = (shader.total_size as usize).max(4);
                out.push(ScannedCg { offset: i, shader });
                i += advance;
                continue;
            }
        }
        i += 1;
    }
    out
}

impl CgShader {
    /// Translate the program to GLSL 330, or return an error that names the
    /// unsupported feature and instruction.
    pub fn translate(&self) -> Result<TranslatedShader> {
        match self.kind {
            ShaderKind::Vertex => translate_vertex(self),
            ShaderKind::Fragment => translate_fragment(self),
        }
    }
}

// ---------------------------------------------------------------------------
// Vertex programs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default)]
struct VpSrc {
    reg_type: u8,
    tmp: u8,
    swz: [u8; 4],
    neg: bool,
    abs: bool,
}

#[derive(Debug, Clone)]
struct VpInstr {
    index: usize,
    vec_op: u8,
    sca_op: u8,
    dst_tmp: u8,
    sca_dst_tmp: u8,
    dst: u8,
    vec_result: bool,
    vec_mask: u8,
    sca_mask: u8,
    src: [VpSrc; 3],
    input_src: u8,
    const_src: u16,
    index_const: bool,
    cond: u8,
    cond_test_enable: bool,
    cond_update: bool,
    saturate: bool,
    end: bool,
}

fn decode_vp_instr(ucode: &[u8], index: usize) -> Result<VpInstr> {
    let off = index * 16;
    let d0 = be32(ucode, off)?;
    let d1 = be32(ucode, off + 4)?;
    let d2 = be32(ucode, off + 8)?;
    let d3 = be32(ucode, off + 12)?;
    let src0_desc = ((d2 >> 23) & 0x1ff) | ((d1 & 0xff) << 9);
    let src1_desc = (d2 >> 6) & 0x1ffff;
    let src2_desc = ((d3 >> 21) & 0x7ff) | ((d2 & 0x3f) << 11);
    let abs = [
        (d0 >> 21) & 1 != 0,
        (d0 >> 22) & 1 != 0,
        (d0 >> 23) & 1 != 0,
    ];
    let mut src = [VpSrc::default(); 3];
    for (n, desc) in [src0_desc, src1_desc, src2_desc].into_iter().enumerate() {
        src[n] = VpSrc {
            reg_type: (desc & 3) as u8,
            tmp: ((desc >> 2) & 0x3f) as u8,
            swz: [
                ((desc >> 14) & 3) as u8,
                ((desc >> 12) & 3) as u8,
                ((desc >> 10) & 3) as u8,
                ((desc >> 8) & 3) as u8,
            ],
            neg: (desc >> 16) & 1 != 0,
            abs: abs[n],
        };
    }
    let vec_mask = (((d3 >> 16) & 1)
        | (((d3 >> 15) & 1) << 1)
        | (((d3 >> 14) & 1) << 2)
        | (((d3 >> 13) & 1) << 3)) as u8;
    let sca_mask = (((d3 >> 20) & 1)
        | (((d3 >> 19) & 1) << 1)
        | (((d3 >> 18) & 1) << 2)
        | (((d3 >> 17) & 1) << 3)) as u8;
    Ok(VpInstr {
        index,
        vec_op: ((d1 >> 22) & 0x1f) as u8,
        sca_op: ((d1 >> 27) & 0x1f) as u8,
        dst_tmp: ((d0 >> 15) & 0x3f) as u8,
        sca_dst_tmp: ((d3 >> 7) & 0x3f) as u8,
        dst: ((d3 >> 2) & 0x1f) as u8,
        vec_result: (d0 >> 30) & 1 != 0,
        vec_mask,
        sca_mask,
        src,
        input_src: ((d1 >> 8) & 0xf) as u8,
        const_src: ((d1 >> 12) & 0x3ff) as u16,
        index_const: (d3 >> 1) & 1 != 0,
        cond: ((d0 >> 10) & 7) as u8,
        cond_test_enable: (d0 >> 13) & 1 != 0,
        cond_update: (d0 >> 14) & 1 != 0 || (d0 >> 29) & 1 != 0,
        saturate: (d0 >> 26) & 1 != 0,
        end: d3 & 1 != 0,
    })
}

fn parse_vp_instructions(shader: &CgShader) -> Result<Vec<VpInstr>> {
    let max = shader.instruction_count as usize;
    if shader.ucode.len() != max * 16 {
        return Err(Error::Format(format!(
            "vertex program ucode is {} bytes but instructionCount is {max} (expected {} bytes)",
            shader.ucode.len(),
            max * 16
        )));
    }
    let mut out = Vec::with_capacity(max);
    for i in 0..max {
        let ins = decode_vp_instr(&shader.ucode, i)?;
        let end = ins.end;
        out.push(ins);
        if end {
            if i + 1 != max {
                return Err(Error::Unsupported(format!(
                    "vertex program end flag is at instruction {i} but instructionCount is {max}; trailing instructions (branch targets) are not supported"
                )));
            }
            return Ok(out);
        }
    }
    Err(Error::Format(format!(
        "vertex program has no end flag in {max} instructions"
    )))
}

struct VpEmitter<'a> {
    shader: &'a CgShader,
    used_inputs: BTreeSet<u8>,
    used_temps: BTreeSet<u8>,
    used_consts: BTreeSet<u16>,
    used_outputs: BTreeSet<u8>,
    lines: Vec<String>,
}

impl<'a> VpEmitter<'a> {
    fn render_src(&mut self, ins: &VpInstr, n: usize) -> Result<String> {
        let s = ins.src[n];
        let mut expr = match s.reg_type {
            1 => {
                self.used_temps.insert(s.tmp);
                format!("r{}", s.tmp)
            }
            2 => {
                self.used_inputs.insert(ins.input_src);
                format!("v{}", ins.input_src)
            }
            3 => {
                if ins.index_const {
                    return Err(Error::Unsupported(format!(
                        "vertex program instruction {}: relative constant addressing (index_const) is not supported",
                        ins.index
                    )));
                }
                if ins.const_src < VP_MAX_CONSTANTS {
                    self.used_consts.insert(ins.const_src);
                    format!("c[{}]", ins.const_src)
                } else {
                    "vec4(0.0)".to_string()
                }
            }
            other => {
                return Err(Error::Format(format!(
                    "vertex program instruction {}: invalid source register type {other}",
                    ins.index
                )))
            }
        };
        expr.push_str(&swizzle_suffix(s.swz));
        if s.abs {
            expr = format!("abs({expr})");
        }
        if s.neg {
            expr = format!("-{expr}");
        }
        Ok(expr)
    }

    fn destinations(&mut self, ins: &VpInstr, is_sca: bool) -> Result<Vec<String>> {
        let mut dests = Vec::new();
        let is_result = if is_sca { !ins.vec_result } else { ins.vec_result };
        let tmp = if is_sca {
            ins.sca_dst_tmp
        } else {
            ins.dst_tmp
        };
        if is_result && ins.dst != 0x1f {
            if ins.dst as usize >= VP_MAX_OUTPUTS {
                return Err(Error::Unsupported(format!(
                    "vertex program instruction {}: output register o[{}] is out of range (0..{})",
                    ins.index,
                    ins.dst,
                    VP_MAX_OUTPUTS - 1
                )));
            }
            self.used_outputs.insert(ins.dst);
            dests.push(format!("o[{}]", ins.dst));
        }
        if tmp != 0x3f {
            self.used_temps.insert(tmp);
            dests.push(format!("r{tmp}"));
        }
        if dests.is_empty() {
            return Err(Error::Unsupported(format!(
                "vertex program instruction {}: instruction has no destination register (condition-code writes are not supported)",
                ins.index
            )));
        }
        Ok(dests)
    }

    /// Return `(destination, write mask, value expression)` triples for one unit.
    fn emit_op(&mut self, ins: &VpInstr, is_sca: bool) -> Result<Vec<(String, u8, String)>> {
        let (op, mask) = if is_sca {
            (ins.sca_op, ins.sca_mask)
        } else {
            (ins.vec_op, ins.vec_mask)
        };
        if op == 0 || mask == 0 {
            return Ok(Vec::new());
        }
        let mut expr = if is_sca {
            let s2 = self.render_src(ins, 2)?;
            match op {
                1 => s2,
                2 => format!("(1.0 / {s2})"),
                3 => format!("clamp(1.0 / {s2}, 5.42101e-20, 1.884467e19)"),
                4 => format!("vec4(1.0 / sqrt(max(({s2}).x, 0.0000000001)))"),
                5 => format!("exp({s2})"),
                6 => format!("log({s2})"),
                13 => format!("log2(max({s2}, vec4(0.0000000001)))"),
                14 => format!("exp2({s2})"),
                15 => format!("sin({s2})"),
                16 => format!("cos({s2})"),
                other => {
                    return Err(Error::Unsupported(format!(
                        "vertex program instruction {}: unsupported scalar opcode {other} ({})",
                        ins.index,
                        op_name(&VP_SCA_NAMES, other)
                    )))
                }
            }
        } else {
            if !matches!(op, 1..=12 | 14..=22) {
                return Err(Error::Unsupported(format!(
                    "vertex program instruction {}: unsupported vector opcode {op} ({})",
                    ins.index,
                    op_name(&VP_VEC_NAMES, op)
                )));
            }
            let s0 = self.render_src(ins, 0)?;
            match op {
                1 | 9 | 10 | 14 | 15 | 22 => {
                    let e = match op {
                        1 => s0,
                        9 => format!("min({s0}, {})", self.render_src(ins, 1)?),
                        10 => format!("max({s0}, {})", self.render_src(ins, 1)?),
                        14 => format!("fract({s0})"),
                        15 => format!("floor({s0})"),
                        _ => format!("sign({s0})"),
                    };
                    e
                }
                2 | 5 | 11 | 12 | 16 | 18 | 19 | 20 => {
                    let s1 = self.render_src(ins, 1)?;
                    match op {
                        2 => format!("({s0} * {s1})"),
                        5 => format!("vec4(dot(({s0}).xyz, ({s1}).xyz))"),
                        11 => format!("vec4(lessThan({s0}, {s1}))"),
                        12 => format!("vec4(greaterThanEqual({s0}, {s1}))"),
                        16 => format!("vec4(equal({s0}, {s1}))"),
                        18 => format!("vec4(greaterThan({s0}, {s1}))"),
                        19 => format!("vec4(lessThanEqual({s0}, {s1}))"),
                        _ => format!("vec4(notEqual({s0}, {s1}))"),
                    }
                }
                3 | 4 | 6 | 7 | 8 => {
                    let s1 = self.render_src(ins, 1)?;
                    let s2 = self.render_src(ins, 2)?;
                    match op {
                        3 => format!("({s0} + {s2})"),
                        4 => format!("({s0} * {s1} + {s2})"),
                        6 => format!("vec4(dot(vec4(({s0}).xyz, 1.0), ({s1})))"),
                        7 => format!("vec4(dot(({s0}), ({s1})))"),
                        _ => format!("vec4(1.0, ({s0}).y * ({s1}).y, ({s0}).z, ({s1}).w)"),
                    }
                }
                17 => "vec4(0.0)".to_string(),
                21 => "vec4(1.0)".to_string(),
                other => {
                    return Err(Error::Unsupported(format!(
                        "vertex program instruction {}: unsupported vector opcode {other} ({})",
                        ins.index,
                        op_name(&VP_VEC_NAMES, other)
                    )))
                }
            }
        };
        if ins.saturate {
            expr = format!("clamp({expr}, 0.0, 1.0)");
        }
        let dests = self.destinations(ins, is_sca)?;
        Ok(dests.into_iter().map(|d| (d, mask, expr.clone())).collect())
    }

    fn emit(&mut self) -> Result<()> {
        let instrs = parse_vp_instructions(self.shader)?;
        for ins in &instrs {
            if ins.cond == 0 {
                continue; // never executes
            }
            if ins.cond != 7 && ins.cond_test_enable {
                return Err(Error::Unsupported(format!(
                    "vertex program instruction {}: predicated execution through condition-code registers (cond={}) is not supported",
                    ins.index, ins.cond
                )));
            }
            if ins.cond_update {
                return Err(Error::Unsupported(format!(
                    "vertex program instruction {}: condition-code register update (cond_update) is not supported",
                    ins.index
                )));
            }
            let vec_ops = self.emit_op(ins, false)?;
            let sca_ops = self.emit_op(ins, true)?;
            if vec_ops.is_empty() && sca_ops.is_empty() {
                continue;
            }
            let assign = |dest: &str, mask: u8, expr: &str| {
                format!("{dest}{} = {};", mask_suffix(mask), mask_rhs(expr, mask))
            };
            if !vec_ops.is_empty() && !sca_ops.is_empty() {
                // The vector and scalar units execute in parallel: compute
                // both results from the old register state before writing.
                let v = format!("_v{}", ins.index);
                let s = format!("_s{}", ins.index);
                self.lines.push(format!("vec4 {v} = {};", vec_ops[0].2));
                self.lines.push(format!("vec4 {s} = {};", sca_ops[0].2));
                for (d, m, _) in &vec_ops {
                    self.lines.push(assign(d, *m, &v));
                }
                for (d, m, _) in &sca_ops {
                    self.lines.push(assign(d, *m, &s));
                }
            } else {
                for (d, m, e) in vec_ops.iter().chain(sca_ops.iter()) {
                    self.lines.push(assign(d, *m, e));
                }
            }
        }
        Ok(())
    }
}

fn translate_vertex(shader: &CgShader) -> Result<TranslatedShader> {
    let mut em = VpEmitter {
        shader,
        used_inputs: BTreeSet::new(),
        used_temps: BTreeSet::new(),
        used_consts: BTreeSet::new(),
        used_outputs: BTreeSet::new(),
        lines: Vec::new(),
    };
    em.emit()?;
    let instructions = shader.instruction_count as usize;
    let mut out = String::new();
    out.push_str("#version 330\n");
    out.push_str("// Translated by PlayBox from an RSX vertex program (CgBinaryProgram profile 7003).\n");
    out.push_str(&format!(
        "// instructionCount={} registerCount={} revision={} parameters={} attributeInputMask={:#06x} attributeOutputMask={:#x} userClipMask={:#x}\n",
        shader.instruction_count,
        shader.register_count,
        shader.binary_format_revision,
        shader.parameter_count,
        shader.attribute_input_mask,
        shader.attribute_output_mask,
        shader.user_clip_mask
    ));
    for i in &em.used_inputs {
        out.push_str(&format!("layout(location = {i}) in vec4 v{i};\n"));
    }
    if !em.used_consts.is_empty() {
        out.push_str(&format!(
            "uniform vec4 c[{VP_MAX_CONSTANTS}]; // transform constants; static indices >= {VP_MAX_CONSTANTS} read as zero\n"
        ));
    }
    if !em.used_outputs.is_empty() {
        out.push_str(&format!("out vec4 o[{VP_MAX_OUTPUTS}];\n"));
    }
    out.push_str("void main() {\n");
    if !em.used_outputs.is_empty() {
        for k in 0..VP_MAX_OUTPUTS {
            out.push_str(&format!("    o[{k}] = vec4(0.0, 0.0, 0.0, 1.0);\n"));
        }
    }
    for t in &em.used_temps {
        out.push_str(&format!("    vec4 r{t} = vec4(0.0);\n"));
    }
    for line in &em.lines {
        out.push_str(&format!("    {line}\n"));
    }
    out.push_str("}\n");
    Ok(TranslatedShader {
        kind: ShaderKind::Vertex,
        glsl: out,
        instructions,
    })
}

// ---------------------------------------------------------------------------
// Fragment programs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default)]
struct FpSrc {
    reg_type: u8,
    tmp: u8,
    fp16: bool,
    swz: [u8; 4],
    neg: bool,
    abs: bool,
}

#[derive(Debug, Clone)]
struct FpInstr {
    index: usize,
    opcode: u8,
    dest: u8,
    fp16_dest: bool,
    set_cond: bool,
    mask: u8,
    src_attr: u8,
    prec: u8,
    no_dest: bool,
    saturate: bool,
    src: [FpSrc; 3],
    exec_if: u8,
    scale: u8,
    prec_mod: [u8; 3],
    use_index_reg: bool,
    perspective_corr: bool,
    cond_reg_index: bool,
    cond_mod_reg_index: bool,
    constant: Option<[f32; 4]>,
}

fn fp_word(ucode: &[u8], off: usize) -> Result<u32> {
    // RSX fragment ucode stores each 32-bit instruction word with its two
    // 16-bit halves swapped relative to the decoded word order.
    Ok(be32(ucode, off)?.rotate_left(16))
}

fn decode_fp_src_common(hex: u32) -> FpSrc {
    FpSrc {
        reg_type: (hex & 3) as u8,
        tmp: ((hex >> 2) & 0x3f) as u8,
        fp16: (hex >> 8) & 1 != 0,
        swz: [
            ((hex >> 9) & 3) as u8,
            ((hex >> 11) & 3) as u8,
            ((hex >> 13) & 3) as u8,
            ((hex >> 15) & 3) as u8,
        ],
        neg: (hex >> 17) & 1 != 0,
        abs: false,
    }
}

fn parse_fp_instructions(shader: &CgShader) -> Result<Vec<FpInstr>> {
    let ucode = &shader.ucode;
    let max = shader.instruction_count as usize;
    let mut out: Vec<FpInstr> = Vec::with_capacity(max);
    let mut off = 0usize;
    loop {
        if off + 16 > ucode.len() {
            return Err(Error::Format(format!(
                "fragment program ucode ends at byte {off} without an end flag ({} bytes total)",
                ucode.len()
            )));
        }
        if out.len() >= max {
            return Err(Error::Format(format!(
                "fragment program has more than instructionCount={max} instructions before an end flag"
            )));
        }
        let dw = fp_word(ucode, off)?;
        let s0w = fp_word(ucode, off + 4)?;
        let s1w = fp_word(ucode, off + 8)?;
        let s2w = fp_word(ucode, off + 12)?;
        let mut src = [
            decode_fp_src_common(s0w),
            decode_fp_src_common(s1w),
            decode_fp_src_common(s2w),
        ];
        src[0].abs = (s0w >> 29) & 1 != 0;
        src[1].abs = (s1w >> 18) & 1 != 0;
        src[2].abs = (s2w >> 18) & 1 != 0;
        let has_const = src.iter().any(|s| s.reg_type == 2);
        let constant = if has_const {
            if off + 32 > ucode.len() {
                return Err(Error::Format(format!(
                    "fragment program instruction {}: constant source but ucode ends at byte {}",
                    out.len(),
                    ucode.len()
                )));
            }
            let mut c = [0f32; 4];
            for (k, lane) in c.iter_mut().enumerate() {
                let w = be32(ucode, off + 16 + 4 * k)?;
                *lane = f32::from_bits(w.rotate_left(16));
            }
            Some(c)
        } else {
            None
        };
        let opcode = (((dw >> 24) & 0x3f) | (((s1w >> 31) & 1) << 6)) as u8;
        let ins = FpInstr {
            index: out.len(),
            opcode,
            dest: ((dw >> 1) & 0x3f) as u8,
            fp16_dest: (dw >> 7) & 1 != 0,
            set_cond: (dw >> 8) & 1 != 0,
            mask: ((dw >> 9) & 0xf) as u8,
            src_attr: ((dw >> 13) & 0xf) as u8,
            prec: ((dw >> 22) & 3) as u8,
            no_dest: (dw >> 30) & 1 != 0,
            saturate: (dw >> 31) & 1 != 0,
            src,
            exec_if: ((s0w >> 18) & 7) as u8,
            scale: ((s1w >> 28) & 7) as u8,
            prec_mod: [
                ((s1w >> 19) & 7) as u8,
                ((s1w >> 22) & 7) as u8,
                ((s1w >> 25) & 7) as u8,
            ],
            use_index_reg: (s2w >> 30) & 1 != 0,
            perspective_corr: (s2w >> 31) & 1 != 0,
            cond_reg_index: (s0w >> 31) & 1 != 0,
            cond_mod_reg_index: (s0w >> 30) & 1 != 0,
            constant,
        };
        let end = dw & 1 != 0;
        off += if has_const { 32 } else { 16 };
        out.push(ins);
        if end {
            if out.len() != max {
                return Err(Error::Unsupported(format!(
                    "fragment program ends at instruction {} but instructionCount is {max}; trailing instructions are not supported",
                    out.len() - 1
                )));
            }
            if off != ucode.len() {
                return Err(Error::Format(format!(
                    "fragment program ucode is {} bytes but its {max} instructions end at byte {off}",
                    ucode.len()
                )));
            }
            return Ok(out);
        }
    }
}

fn render_fp_src(
    ins: &FpInstr,
    n: usize,
    used_inputs: &mut BTreeSet<u8>,
    helpers: &mut FpHelpers,
) -> Result<String> {
    let s = ins.src[n];
    let mut expr = match s.reg_type {
        0 => format!("r{}", s.tmp),
        1 => {
            if ins.use_index_reg {
                return Err(Error::Unsupported(format!(
                    "fragment program instruction {}: indexed attribute reads (use_index_reg) are not supported",
                    ins.index
                )));
            }
            let id = ins.src_attr;
            if id as usize >= FP_INPUT_NAMES.len() {
                return Err(Error::Unsupported(format!(
                    "fragment program instruction {}: input attribute {id} is unnamed and not supported",
                    ins.index
                )));
            }
            if ins.perspective_corr && (4..=13).contains(&id) {
                return Err(Error::Unsupported(format!(
                    "fragment program instruction {}: perspective-corrected texture coordinate fetch TEX{} is not supported",
                    ins.index,
                    id - 4
                )));
            }
            used_inputs.insert(id);
            let name = format!("v{}", FP_INPUT_NAMES[id as usize]);
            if id == 1 || id == 2 {
                format!("clamp({name}, 0.0, 1.0)")
            } else {
                name
            }
        }
        2 => {
            let c = ins.constant.ok_or_else(|| {
                Error::Format(format!(
                    "fragment program instruction {}: constant source without embedded constant",
                    ins.index
                ))
            })?;
            format!(
                "vec4({}, {}, {}, {})",
                glsl_f32(c[0]),
                glsl_f32(c[1]),
                glsl_f32(c[2]),
                glsl_f32(c[3])
            )
        }
        other => {
            return Err(Error::Format(format!(
                "fragment program instruction {}: invalid source register type {other}",
                ins.index
            )))
        }
    };
    expr.push_str(&swizzle_suffix(s.swz));
    let pm = ins.prec_mod[n];
    if pm == 4 {
        helpers.precision_clamp = true;
        expr = format!("_pb_precision_clamp({expr}, 0.0, 1.0)");
    }
    if s.abs {
        expr = format!("abs({expr})");
    }
    if pm != 0 && pm != 4 {
        expr = fp_source_clamp(expr, pm, helpers);
    }
    if s.neg {
        expr = format!("-{expr}");
    }
    Ok(expr)
}

fn fp_expr(op: u8, s0: &str, s1: &str, s2: &str) -> Option<String> {
    Some(match op {
        1 => s0.to_string(),                                        // MOV
        2 => format!("({s0} * {s1})"),                              // MUL
        3 => format!("({s0} + {s1})"),                              // ADD
        4 => format!("({s0} * {s1} + {s2})"),                       // MAD
        5 => format!("vec4(dot(({s0}).xyz, ({s1}).xyz))"),          // DP3
        6 => format!("vec4(dot(({s0}), ({s1})))"),                  // DP4
        7 => format!("vec4(1.0, ({s0}).y * ({s1}).y, ({s0}).z, ({s1}).w)"), // DST
        8 => format!("min({s0}, {s1})"),                            // MIN
        9 => format!("max({s0}, {s1})"),                            // MAX
        10 => format!("vec4(lessThan({s0}, {s1}))"),                // SLT
        11 => format!("vec4(greaterThanEqual({s0}, {s1}))"),        // SGE
        12 => format!("vec4(lessThanEqual({s0}, {s1}))"),           // SLE
        13 => format!("vec4(greaterThan({s0}, {s1}))"),             // SGT
        14 => format!("vec4(notEqual({s0}, {s1}))"),                // SNE
        15 => format!("vec4(equal({s0}, {s1}))"),                   // SEQ
        16 => format!("fract({s0})"),                               // FRC
        17 => format!("floor({s0})"),                               // FLR
        26 => format!("vec4(1.0 / ({s0}).x)"),                      // RCP
        27 => format!("vec4(1.0 / sqrt(abs(({s0}).x)))"),           // RSQ
        28 => format!("vec4(exp2(({s0}).x))"),                      // EX2
        29 => format!("vec4(log2(({s0}).x))"),                      // LG2
        31 => format!("mix({s2}, {s1}, {s0})"),                     // LRP
        32 => "vec4(1.0)".to_string(),                              // STR
        33 => "vec4(0.0)".to_string(),                              // SFL
        34 => format!("vec4(cos(({s0}).x))"),                       // COS
        35 => format!("vec4(sin(({s0}).x))"),                       // SIN
        56 => format!("vec4(dot(({s0}).xy, ({s1}).xy))"),           // DP2
        58 => format!("({s0} / ({s1}).x)"),                         // DIV
        _ => return None,
    })
}

/// Opcodes whose destination result is exempt from the precision clamp
/// (RPCS3's FragmentProgramDecompiler `SetDst` switch: MIN, MAX, FRC, LG2,
/// COS and SIN among the supported opcodes).
fn fp_prec_exempt(op: u8) -> bool {
    matches!(op, 8 | 9 | 16 | 29 | 34 | 35)
}

/// Number of source operands an opcode reads, or `None` if unsupported.
fn fp_arity(op: u8) -> Option<usize> {
    match op {
        1 | 16 | 17 | 26 | 27 | 28 | 29 | 32 | 33 | 34 | 35 => Some(1),
        2 | 3 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 | 56 | 58 => Some(2),
        4 | 31 => Some(3),
        _ => None,
    }
}

fn translate_fragment(shader: &CgShader) -> Result<TranslatedShader> {
    if shader.output_from_h0 {
        return Err(Error::Unsupported(
            "fragment program exports color from H0; fp16 (half) registers are not supported".into(),
        ));
    }
    if shader.depth_replace != 0 {
        return Err(Error::Unsupported(format!(
            "fragment program sets depth_replace={}; depth output (R1.z to gl_FragDepth) is not supported",
            shader.depth_replace
        )));
    }
    if shader.pixel_kill != 0 {
        return Err(Error::Unsupported(format!(
            "fragment program pixel-kill header flag is {:#x}; KIL is not supported",
            shader.pixel_kill
        )));
    }
    let instrs = parse_fp_instructions(shader)?;
    let mut used_inputs: BTreeSet<u8> = BTreeSet::new();
    let mut used_regs: BTreeSet<u8> = BTreeSet::new();
    let mut lines: Vec<String> = Vec::new();
    let mut helpers = FpHelpers::default();
    for ins in &instrs {
        if ins.opcode == 0 {
            continue; // NOP
        }
        let arity = fp_arity(ins.opcode).ok_or_else(|| {
            Error::Unsupported(format!(
                "fragment program instruction {}: unsupported opcode {} ({})",
                ins.index,
                ins.opcode,
                op_name(&FP_OP_NAMES, ins.opcode)
            ))
        })?;
        for s in &ins.src[..arity] {
            if s.reg_type == 0 {
                used_regs.insert(s.tmp);
            }
        }
        if ins.fp16_dest || ins.src[..arity].iter().any(|s| s.fp16) {
            return Err(Error::Unsupported(format!(
                "fragment program instruction {}: fp16 (half) registers are not supported (opcode {})",
                ins.index,
                op_name(&FP_OP_NAMES, ins.opcode)
            )));
        }
        if ins.set_cond || ins.cond_reg_index || ins.cond_mod_reg_index {
            return Err(Error::Unsupported(format!(
                "fragment program instruction {}: condition-code registers are not supported (opcode {})",
                ins.index,
                op_name(&FP_OP_NAMES, ins.opcode)
            )));
        }
        if ins.exec_if == 0 {
            continue; // never executes
        }
        if ins.exec_if != 7 {
            return Err(Error::Unsupported(format!(
                "fragment program instruction {}: predicated execution (exec_if={:#x}) is not supported (opcode {})",
                ins.index,
                ins.exec_if,
                op_name(&FP_OP_NAMES, ins.opcode)
            )));
        }
        let mut args = ["vec4(0.0)".to_string(), "vec4(0.0)".to_string(), "vec4(0.0)".to_string()];
        for (n, slot) in args.iter_mut().enumerate().take(arity) {
            *slot = render_fp_src(ins, n, &mut used_inputs, &mut helpers)?;
        }
        let mut expr = fp_expr(ins.opcode, &args[0], &args[1], &args[2]).ok_or_else(|| {
            Error::Unsupported(format!(
                "fragment program instruction {}: unsupported opcode {} ({})",
                ins.index,
                ins.opcode,
                op_name(&FP_OP_NAMES, ins.opcode)
            ))
        })?;
        if ins.scale != 0 {
            let (op, factor) = match ins.scale {
                1 => ("*", "2.0"),
                2 => ("*", "4.0"),
                3 => ("*", "8.0"),
                5 => ("/", "2.0"),
                6 => ("/", "4.0"),
                7 => ("/", "8.0"),
                other => {
                    return Err(Error::Format(format!(
                        "fragment program instruction {}: invalid scale modifier {other}",
                        ins.index
                    )))
                }
            };
            expr = format!("({expr} {op} {factor})");
        }
        if ins.saturate {
            helpers.precision_clamp = true;
            expr = format!("_pb_precision_clamp({expr}, 0.0, 1.0)");
        } else if ins.prec != 0 && !fp_prec_exempt(ins.opcode) {
            expr = fp_dest_clamp(expr, ins.prec, &mut helpers);
        }
        if ins.no_dest {
            continue; // result discarded; condition codes are rejected above
        }
        if ins.dest as usize >= FP_MAX_REGISTERS {
            return Err(Error::Unsupported(format!(
                "fragment program instruction {}: destination register R{} is outside R0-R{}",
                ins.index,
                ins.dest,
                FP_MAX_REGISTERS - 1
            )));
        }
        if ins.mask == 0 {
            continue;
        }
        used_regs.insert(ins.dest);
        lines.push(format!(
            "r{}{} = {};",
            ins.dest,
            mask_suffix(ins.mask),
            mask_rhs(&expr, ins.mask)
        ));
    }
    let instructions = instrs.len();
    let mut out = String::new();
    out.push_str("#version 330\n");
    out.push_str("// Translated by PlayBox from an RSX fragment program (CgBinaryProgram profile 7004).\n");
    out.push_str(&format!(
        "// instructionCount={} registerCount={} revision={} parameters={} outputFromH0={} depthReplace={} pixelKill={}\n",
        shader.instruction_count,
        shader.register_count,
        shader.binary_format_revision,
        shader.parameter_count,
        shader.output_from_h0,
        shader.depth_replace,
        shader.pixel_kill
    ));
    let helper_defs = helpers.defs();
    if !helper_defs.is_empty() {
        out.push_str(&helper_defs);
    }
    for i in &used_inputs {
        out.push_str(&format!("in vec4 v{};\n", FP_INPUT_NAMES[*i as usize]));
    }
    for n in 0..4 {
        out.push_str(&format!("out vec4 ocol{n};\n"));
    }
    out.push_str("void main() {\n");
    // R0, R2, R3 and R4 are the four colour output registers; they are
    // zero-initialized like the other registers.
    let outputs = [0u8, 2, 3, 4];
    let mut declared: BTreeSet<u8> = BTreeSet::new();
    for r in outputs.iter().chain(used_regs.iter()) {
        if declared.insert(*r) {
            out.push_str(&format!("    vec4 r{r} = vec4(0.0);\n"));
        }
    }
    for line in &lines {
        out.push_str(&format!("    {line}\n"));
    }
    for (i, r) in outputs.iter().enumerate() {
        out.push_str(&format!("    ocol{i} = r{r};\n"));
    }
    out.push_str("}\n");
    Ok(TranslatedShader {
        kind: ShaderKind::Fragment,
        glsl: out,
        instructions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{cg_blob, fp_instr};

    fn xyzw() -> [u32; 4] {
        [0, 1, 2, 3]
    }

    // ----- vertex program test encoder --------------------------------------

    fn vp_desc(reg_type: u32, tmp: u32, swz: [u32; 4], neg: bool) -> u32 {
        (reg_type & 3)
            | ((tmp & 0x3f) << 2)
            | ((swz[0] & 3) << 14)
            | ((swz[1] & 3) << 12)
            | ((swz[2] & 3) << 10)
            | ((swz[3] & 3) << 8)
            | ((neg as u32) << 16)
    }

    #[derive(Clone)]
    struct Vp {
        vec_op: u32,
        sca_op: u32,
        dst: u32,
        dst_tmp: u32,
        sca_dst_tmp: u32,
        vec_result: bool,
        vec_mask: u32,
        sca_mask: u32,
        src: [u32; 3],
        src_abs: [bool; 3],
        input_src: u32,
        const_src: u32,
        cond: u32,
        cond_test_enable: bool,
        cond_update: bool,
        saturate: bool,
        index_const: bool,
        end: bool,
    }

    impl Default for Vp {
        fn default() -> Self {
            Self {
                vec_op: 0,
                sca_op: 0,
                dst: 0x1f,
                dst_tmp: 0x3f,
                sca_dst_tmp: 0x3f,
                vec_result: true,
                vec_mask: 0xf,
                sca_mask: 0xf,
                src: [0; 3],
                src_abs: [false; 3],
                input_src: 0,
                const_src: 0,
                cond: 7,
                cond_test_enable: false,
                cond_update: false,
                saturate: false,
                index_const: false,
                end: false,
            }
        }
    }

    impl Vp {
        fn bytes(&self) -> [u8; 16] {
            let d0 = ((self.src_abs[0] as u32) << 21)
                | ((self.src_abs[1] as u32) << 22)
                | ((self.src_abs[2] as u32) << 23)
                | ((self.dst_tmp & 0x3f) << 15)
                | ((self.cond & 7) << 10)
                | ((self.cond_test_enable as u32) << 13)
                | ((self.cond_update as u32) << 14)
                | ((self.saturate as u32) << 26)
                | ((self.vec_result as u32) << 30);
            let d1 = ((self.src[0] >> 9) & 0xff)
                | ((self.input_src & 0xf) << 8)
                | ((self.const_src & 0x3ff) << 12)
                | ((self.vec_op & 0x1f) << 22)
                | ((self.sca_op & 0x1f) << 27);
            let d2 = ((self.src[2] >> 11) & 0x3f)
                | ((self.src[1] & 0x1ffff) << 6)
                | ((self.src[0] & 0x1ff) << 23);
            // D3 stores the write masks in reverse lane order: bit 16 = x
            // down to bit 13 = w for vec, bits 20..17 for sca.
            let rev = |m: u32| {
                (((m >> 0) & 1) << 3)
                    | (((m >> 1) & 1) << 2)
                    | (((m >> 2) & 1) << 1)
                    | ((m >> 3) & 1)
            };
            let d3 = (self.end as u32)
                | ((self.index_const as u32) << 1)
                | ((self.dst & 0x1f) << 2)
                | ((self.sca_dst_tmp & 0x3f) << 7)
                | (rev(self.vec_mask & 0xf) << 13)
                | (rev(self.sca_mask & 0xf) << 17)
                | ((self.src[2] & 0x7ff) << 21);
            let mut out = [0u8; 16];
            for (i, w) in [d0, d1, d2, d3].iter().enumerate() {
                out[i * 4..i * 4 + 4].copy_from_slice(&w.to_be_bytes());
            }
            out
        }
    }

    fn vp_shader(instrs: &[Vp]) -> CgShader {
        let mut ucode = Vec::new();
        for i in instrs {
            ucode.extend_from_slice(&i.bytes());
        }
        let blob = cg_blob(7003, instrs.len() as u32, 8, false, &ucode);
        parse_cg_binary(&blob).unwrap()
    }

    // ----- fragment program test encoder ------------------------------------

    fn fp_src(reg_type: u32, tmp: u32, swz: [u32; 4], neg: bool) -> u32 {
        (reg_type & 3)
            | ((tmp & 0x3f) << 2)
            | ((swz[0] & 3) << 9)
            | ((swz[1] & 3) << 11)
            | ((swz[2] & 3) << 13)
            | ((swz[3] & 3) << 15)
            | ((neg as u32) << 17)
    }

    fn fp_src0(reg_type: u32, tmp: u32, swz: [u32; 4], neg: bool, exec_if: u32) -> u32 {
        fp_src(reg_type, tmp, swz, neg) | ((exec_if & 7) << 18)
    }

    fn fp_dst(end: bool, opcode: u32, dest: u32, mask: u32) -> u32 {
        (end as u32) | ((dest & 0x3f) << 1) | ((mask & 0xf) << 9) | ((opcode & 0x3f) << 24)
    }

    fn fp_const(v: [f32; 4]) -> [u8; 16] {
        let mut out = [0u8; 16];
        for (k, x) in v.iter().enumerate() {
            out[4 * k..4 * k + 4].copy_from_slice(&x.to_bits().rotate_left(16).to_be_bytes());
        }
        out
    }

    fn fp_shader(ucode: &[u8], count: u32, output_from_h0: bool) -> CgShader {
        let blob = cg_blob(7004, count, 8, output_from_h0, ucode);
        parse_cg_binary(&blob).unwrap()
    }

    // ----- container tests ---------------------------------------------------

    #[test]
    fn rejects_truncated_and_unknown_containers() {
        let err = parse_cg_binary(&[0u8; 16]).unwrap_err().to_string();
        assert!(err.contains("truncated"), "{err}");
        let err = parse_cg_binary(&[0u8; 64]).unwrap_err().to_string();
        assert!(err.contains("profile 0"), "{err}");
    }

    #[test]
    fn rejects_bad_container_ranges() {
        let mut blob = cg_blob(7003, 1, 4, false, &[0u8; 16]);
        // ucodeSize 0
        blob[24..28].copy_from_slice(&0u32.to_be_bytes());
        let err = parse_cg_binary(&blob).unwrap_err().to_string();
        assert!(err.contains("ucodeSize 0"), "{err}");
        // totalSize larger than the data
        let mut blob = cg_blob(7003, 1, 4, false, &[0u8; 16]);
        blob[8..12].copy_from_slice(&0x0010_0000u32.to_be_bytes());
        let err = parse_cg_binary(&blob).unwrap_err().to_string();
        assert!(err.contains("totalSize"), "{err}");
    }

    #[test]
    fn scans_blobs_embedded_in_larger_data() {
        let vp = cg_blob(7003, 1, 4, false, &Vp { end: true, ..Default::default() }.bytes());
        let fp = cg_blob(7004, 1, 4, false, &fp_instr(fp_dst(true, 0, 0, 0xf), 0, 0, 0));
        let mut data = b"junk!!!".to_vec();
        let vp_off = data.len();
        data.extend_from_slice(&vp);
        let fp_off = data.len();
        data.extend_from_slice(&fp);
        data.extend_from_slice(b"trailing");
        // A false magic that fails validation must be skipped.
        let hits = scan_cg_binaries(&data);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].offset, vp_off);
        assert_eq!(hits[0].shader.kind, ShaderKind::Vertex);
        assert_eq!(hits[1].offset, fp_off);
        assert_eq!(hits[1].shader.kind, ShaderKind::Fragment);

        let mut fake = vec![0u8, 0, 0x1b, 0x5b];
        fake.extend_from_slice(&[0xff; 64]);
        assert!(scan_cg_binaries(&fake).is_empty());
    }

    // ----- vertex program tests ---------------------------------------------

    #[test]
    fn vertex_mov_writes_output_and_temp() {
        let shader = vp_shader(&[
            Vp {
                vec_op: 1,
                src: [vp_desc(1, 0, xyzw(), false), 0, 0],
                dst: 1,
                dst_tmp: 2,
                ..Default::default()
            },
            Vp {
                end: true,
                ..Default::default()
            },
        ]);
        let t = shader.translate().unwrap();
        assert_eq!(t.instructions, 2);
        assert!(t.glsl.starts_with("#version 330\n"), "{}", t.glsl);
        assert!(t.glsl.contains("// Translated by PlayBox"), "{}", t.glsl);
        assert!(t.glsl.contains("out vec4 o[22];"), "{}", t.glsl);
        assert!(!t.glsl.contains("uniform vec4 c"), "{}", t.glsl);
        assert!(!t.glsl.contains("layout(location"), "{}", t.glsl);
        assert!(t.glsl.contains("vec4 r0 = vec4(0.0);"), "{}", t.glsl);
        assert!(t.glsl.contains("vec4 r2 = vec4(0.0);"), "{}", t.glsl);
        assert!(t.glsl.contains("    o[1] = r0;"), "{}", t.glsl);
        assert!(t.glsl.contains("    r2 = r0;"), "{}", t.glsl);
        // All 22 outputs are initialized to (0, 0, 0, 1) before the program.
        let init0 = t.glsl.find("    o[0] = vec4(0.0, 0.0, 0.0, 1.0);").expect(&t.glsl);
        let init21 = t.glsl.find("    o[21] = vec4(0.0, 0.0, 0.0, 1.0);").expect(&t.glsl);
        let write = t.glsl.find("    o[1] = r0;").expect(&t.glsl);
        assert!(init0 < init21 && init21 < write, "{}", t.glsl);
    }

    #[test]
    fn vertex_mad_with_input_and_constant_then_scalar_rcp() {
        let shader = vp_shader(&[
            Vp {
                vec_op: 4,
                dst: 0,
                dst_tmp: 0x3f,
                src: [
                    vp_desc(2, 0, xyzw(), false),       // input v0
                    vp_desc(3, 5, [0, 0, 0, 0], false), // constant c[5].xxxx
                    vp_desc(1, 1, xyzw(), false),       // temp r1
                ],
                input_src: 0,
                const_src: 5,
                ..Default::default()
            },
            Vp {
                sca_op: 2, // RCP
                vec_result: false,
                dst: 0x1f,
                sca_dst_tmp: 3,
                src: [0, 0, vp_desc(1, 1, [0, 0, 0, 0], false)],
                end: true,
                ..Default::default()
            },
        ]);
        let t = shader.translate().unwrap();
        assert!(t.glsl.contains("layout(location = 0) in vec4 v0;"), "{}", t.glsl);
        assert!(t.glsl.contains("uniform vec4 c[468];"), "{}", t.glsl);
        assert!(
            t.glsl.contains("    o[0] = (v0 * c[5].xxxx + r1);"),
            "{}",
            t.glsl
        );
        assert!(t.glsl.contains("    r3 = (1.0 / r1.xxxx);"), "{}", t.glsl);
        // The scalar instruction used vec_result=false with dst=0x1f: its
        // result must go only to r3, never to o[].
        assert!(!t.glsl.contains("o[31]"), "{}", t.glsl);
    }

    #[test]
    fn vertex_dual_issue_reads_old_state_for_both_units() {
        let shader = vp_shader(&[
            Vp {
                vec_op: 1, // MOV r2 = r0
                sca_op: 1, // MOV r3 = r2 (reads the value before the vec op)
                dst: 0x1f,
                dst_tmp: 2,
                sca_dst_tmp: 3,
                src: [vp_desc(1, 0, xyzw(), false), 0, vp_desc(1, 2, xyzw(), false)],
                end: true,
                ..Default::default()
            },
        ]);
        let t = shader.translate().unwrap();
        let v_decl = t.glsl.find("vec4 _v0 = r0;").expect(&t.glsl);
        let s_decl = t.glsl.find("vec4 _s0 = r2;").expect(&t.glsl);
        let v_write = t.glsl.find("r2 = _v0;").expect(&t.glsl);
        let s_write = t.glsl.find("r3 = _s0;").expect(&t.glsl);
        assert!(v_decl < v_write && s_decl < s_write, "{}", t.glsl);
        assert!(v_decl < s_decl, "{}", t.glsl);
    }

    #[test]
    fn vertex_saturate_and_high_constant_reads_zero() {
        let shader = vp_shader(&[
            Vp {
                vec_op: 1,
                dst: 0,
                src: [
                    vp_desc(3, 0, xyzw(), false),
                    0,
                    0,
                ],
                const_src: 500,
                saturate: true,
                end: true,
                ..Default::default()
            },
        ]);
        let t = shader.translate().unwrap();
        assert!(t.glsl.contains("o[0] = clamp(vec4(0.0), 0.0, 1.0);"), "{}", t.glsl);
        assert!(!t.glsl.contains("uniform vec4 c"), "{}", t.glsl);
    }

    #[test]
    fn vertex_mask_and_negate_abs() {
        let shader = vp_shader(&[
            Vp {
                vec_op: 2, // MUL o[2].xy = abs(-v1.zzzz) * r3.yzwx
                dst: 2,
                vec_mask: 0x3,
                src: [
                    vp_desc(2, 0, [2, 2, 2, 2], true),
                    vp_desc(1, 3, [1, 2, 3, 0], false),
                    0,
                ],
                src_abs: [true, false, false],
                input_src: 1,
                end: true,
                ..Default::default()
            },
        ]);
        let t = shader.translate().unwrap();
        assert!(
            t.glsl.contains("o[2].xy = (-abs(v1.zzzz) * r3.yzwx).xy;"),
            "{}",
            t.glsl
        );
    }

    #[test]
    fn vertex_rejects_unsupported_features_loudly() {
        // ARL
        let shader = vp_shader(&[Vp {
            vec_op: 13,
            dst: 0,
            end: true,
            ..Default::default()
        }]);
        let err = shader.translate().unwrap_err().to_string();
        assert!(err.contains("unsupported vector opcode 13 (ARL)"), "{err}");
        assert!(err.contains("instruction 0"), "{err}");

        // Scalar LIT
        let shader = vp_shader(&[Vp {
            sca_op: 7,
            vec_result: false,
            dst_tmp: 0x3f,
            sca_dst_tmp: 1,
            src: [0, 0, vp_desc(1, 0, xyzw(), false)],
            end: true,
            ..Default::default()
        }]);
        let err = shader.translate().unwrap_err().to_string();
        assert!(err.contains("unsupported scalar opcode 7 (LIT)"), "{err}");

        // Predicated write
        let shader = vp_shader(&[Vp {
            vec_op: 1,
            dst: 0,
            cond: 1,
            cond_test_enable: true,
            src: [vp_desc(1, 0, xyzw(), false), 0, 0],
            end: true,
            ..Default::default()
        }]);
        let err = shader.translate().unwrap_err().to_string();
        assert!(err.contains("condition-code registers"), "{err}");

        // Relative constant addressing
        let shader = vp_shader(&[Vp {
            vec_op: 1,
            dst: 0,
            index_const: true,
            src: [vp_desc(3, 0, xyzw(), false), 0, 0],
            end: true,
            ..Default::default()
        }]);
        let err = shader.translate().unwrap_err().to_string();
        assert!(err.contains("index_const"), "{err}");

        // Invalid source register type 0
        let shader = vp_shader(&[Vp {
            vec_op: 1,
            dst: 0,
            src: [vp_desc(0, 0, xyzw(), false), 0, 0],
            end: true,
            ..Default::default()
        }]);
        let err = shader.translate().unwrap_err().to_string();
        assert!(err.contains("invalid source register type 0"), "{err}");
    }

    #[test]
    fn vertex_rejects_missing_end_flag_and_trailing_instructions() {
        // instructionCount 1 but no end flag: parser reads a second instruction
        let shader = vp_shader(&[Vp {
            vec_op: 0,
            ..Default::default()
        }]);
        let err = shader.translate().unwrap_err().to_string();
        assert!(err.contains("no end flag"), "{err}");

        // End flag on the first of two instructions.
        let shader = vp_shader(&[
            Vp {
                end: true,
                ..Default::default()
            },
            Vp::default(),
        ]);
        let err = shader.translate().unwrap_err().to_string();
        assert!(err.contains("trailing instructions"), "{err}");
    }

    // ----- fragment program tests -------------------------------------------

    #[test]
    fn fragment_mad_with_constant_then_mov_output() {
        let mut ucode = Vec::new();
        // MAD R2, R1, const(1,2,3,4), vTEX0   (src_attr = 4 = TEX0)
        let dst0 = fp_dst(false, 4, 2, 0xf) | (4 << 13);
        ucode.extend_from_slice(&fp_instr(
            dst0,
            fp_src0(0, 1, xyzw(), false, 7),
            fp_src(2, 0, xyzw(), false),
            fp_src(1, 0, xyzw(), false),
        ));
        ucode.extend_from_slice(&fp_const([1.0, 2.0, 3.0, 4.0]));
        // MOV R0, R2 (end)
        ucode.extend_from_slice(&fp_instr(
            fp_dst(true, 1, 0, 0xf),
            fp_src0(0, 2, xyzw(), false, 7),
            fp_src(0, 0, xyzw(), false),
            fp_src(0, 0, xyzw(), false),
        ));
        let shader = fp_shader(&ucode, 2, false);
        let t = shader.translate().unwrap();
        assert_eq!(t.kind, ShaderKind::Fragment);
        assert_eq!(t.instructions, 2);
        assert!(t.glsl.contains("in vec4 vTEX0;"), "{}", t.glsl);
        assert_eq!(
            t.glsl.matches("in vec4").count(),
            1,
            "only the used input is declared:\n{}",
            t.glsl
        );
        assert!(!t.glsl.contains("vWPOS"), "{}", t.glsl);
        assert!(t.glsl.contains("vec4 r1 = vec4(0.0);"), "{}", t.glsl);
        assert!(
            t.glsl.contains("    r2 = (r1 * vec4(1.0, 2.0, 3.0, 4.0) + vTEX0);"),
            "{}",
            t.glsl
        );
        assert!(t.glsl.contains("    r0 = r2;"), "{}", t.glsl);
        for n in 0..4 {
            assert!(t.glsl.contains(&format!("    ocol{n} = r{};\n", [0, 2, 3, 4][n])), "{}", t.glsl);
        }
    }

    #[test]
    fn fragment_scale_saturate_mask_and_col_input_clamp() {
        let mut ucode = Vec::new();
        // ADD R5.xy, vCOL0, -R4.zwww  with scale x2 (scale=1) and saturate.
        let dst = fp_dst(true, 3, 5, 0x3) | (1 << 13) | (1 << 31);
        let s0 = fp_src0(1, 0, xyzw(), false, 7);
        let s1 = fp_src(0, 4, [2, 3, 3, 3], true) | (1 << 28); // scale = *2
        let s2 = fp_src(0, 0, xyzw(), false);
        ucode.extend_from_slice(&fp_instr(dst, s0, s1, s2));
        let shader = fp_shader(&ucode, 1, false);
        let t = shader.translate().unwrap();
        assert!(t.glsl.contains("in vec4 vCOL0;"), "{}", t.glsl);
        assert!(
            t.glsl.contains(
                "    r5.xy = _pb_precision_clamp(((clamp(vCOL0, 0.0, 1.0) + -r4.zwww) * 2.0), 0.0, 1.0).xy;"
            ),
            "{}",
            t.glsl
        );
    }

    #[test]
    fn fragment_scalar_ops_replicate_x_and_use_expected_formulas() {
        let cases: [(u32, &str, &str); 6] = [
            (26, "vec4(1.0 / (r1).x)", "RCP"),
            (27, "vec4(1.0 / sqrt(abs((r1).x)))", "RSQ"),
            (28, "vec4(exp2((r1).x))", "EX2"),
            (29, "vec4(log2((r1).x))", "LG2"),
            (34, "vec4(cos((r1).x))", "COS"),
            (35, "vec4(sin((r1).x))", "SIN"),
        ];
        for (op, expected, name) in cases {
            let mut ucode = Vec::new();
            ucode.extend_from_slice(&fp_instr(
                fp_dst(true, op, 3, 0xf),
                fp_src0(0, 1, xyzw(), false, 7),
                fp_src(0, 0, xyzw(), false),
                fp_src(0, 0, xyzw(), false),
            ));
            let t = fp_shader(&ucode, 1, false).translate().unwrap();
            let line = format!("    r3 = {expected};");
            assert!(t.glsl.contains(&line), "{name}: missing {line:?} in\n{}", t.glsl);
        }
    }

    #[test]
    fn fragment_lrp_dp2_div_dst_and_compare_forms() {
        let mut ucode = Vec::new();
        // LRP R1, R2, R3, R4 = mix(r4, r3, r2)
        ucode.extend_from_slice(&fp_instr(
            fp_dst(false, 31, 1, 0xf),
            fp_src0(0, 2, xyzw(), false, 7),
            fp_src(0, 3, xyzw(), false),
            fp_src(0, 4, xyzw(), false),
        ));
        // DP2 R6, R1, R2
        ucode.extend_from_slice(&fp_instr(
            fp_dst(false, 56, 6, 0xf),
            fp_src0(0, 1, xyzw(), false, 7),
            fp_src(0, 2, xyzw(), false),
            fp_src(0, 0, xyzw(), false),
        ));
        // DIV R7, R6, R1
        ucode.extend_from_slice(&fp_instr(
            fp_dst(false, 58, 7, 0xf),
            fp_src0(0, 6, xyzw(), false, 7),
            fp_src(0, 1, xyzw(), false),
            fp_src(0, 0, xyzw(), false),
        ));
        // DST R8, R0, R1
        ucode.extend_from_slice(&fp_instr(
            fp_dst(false, 7, 8, 0xf),
            fp_src0(0, 0, xyzw(), false, 7),
            fp_src(0, 1, xyzw(), false),
            fp_src(0, 0, xyzw(), false),
        ));
        // SLT R0, R7, R8 (end)
        ucode.extend_from_slice(&fp_instr(
            fp_dst(true, 10, 0, 0xf),
            fp_src0(0, 7, xyzw(), false, 7),
            fp_src(0, 8, xyzw(), false),
            fp_src(0, 0, xyzw(), false),
        ));
        let t = fp_shader(&ucode, 5, false).translate().unwrap();
        for line in [
            "    r1 = mix(r4, r3, r2);",
            "    r6 = vec4(dot((r1).xy, (r2).xy));",
            "    r7 = (r6 / (r1).x);",
            "    r8 = vec4(1.0, (r0).y * (r1).y, (r0).z, (r1).w);",
            "    r0 = vec4(lessThan(r7, r8));",
        ] {
            assert!(t.glsl.contains(line), "missing {line:?} in\n{}", t.glsl);
        }
    }

    #[test]
    fn fragment_rejects_unsupported_features_loudly() {
        // TEX fetch (opcode 23)
        let mut ucode = Vec::new();
        ucode.extend_from_slice(&fp_instr(
            fp_dst(true, 23, 0, 0xf),
            fp_src0(0, 0, xyzw(), false, 7),
            fp_src(0, 0, xyzw(), false),
            fp_src(0, 0, xyzw(), false),
        ));
        let err = fp_shader(&ucode, 1, false).translate().unwrap_err().to_string();
        assert!(err.contains("unsupported opcode 23 (TEX)"), "{err}");

        // fp16 source register
        let mut ucode = Vec::new();
        ucode.extend_from_slice(&fp_instr(
            fp_dst(true, 1, 0, 0xf),
            fp_src0(0, 1, xyzw(), false, 7) | (1 << 8),
            fp_src(0, 0, xyzw(), false),
            fp_src(0, 0, xyzw(), false),
        ));
        let err = fp_shader(&ucode, 1, false).translate().unwrap_err().to_string();
        assert!(err.contains("fp16"), "{err}");

        // partial exec_if predication
        let mut ucode = Vec::new();
        ucode.extend_from_slice(&fp_instr(
            fp_dst(true, 1, 0, 0xf),
            fp_src0(0, 1, xyzw(), false, 5),
            fp_src(0, 0, xyzw(), false),
            fp_src(0, 0, xyzw(), false),
        ));
        let err = fp_shader(&ucode, 1, false).translate().unwrap_err().to_string();
        assert!(err.contains("predicated execution"), "{err}");

        // set_cond / condition code registers
        let mut ucode = Vec::new();
        ucode.extend_from_slice(&fp_instr(
            fp_dst(true, 1, 0, 0xf) | (1 << 8),
            fp_src0(0, 1, xyzw(), false, 7),
            fp_src(0, 0, xyzw(), false),
            fp_src(0, 0, xyzw(), false),
        ));
        let err = fp_shader(&ucode, 1, false).translate().unwrap_err().to_string();
        assert!(err.contains("condition-code registers"), "{err}");

        // output from H0
        let mut ucode = Vec::new();
        ucode.extend_from_slice(&fp_instr(
            fp_dst(true, 0, 0, 0xf),
            0,
            0,
            0,
        ));
        let err = fp_shader(&ucode, 1, true).translate().unwrap_err().to_string();
        assert!(err.contains("H0"), "{err}");
    }

    #[test]
    fn fragment_exec_if_zero_is_skipped_and_constant_after_end_is_rejected() {
        // exec_if == 0: instruction never executes, no register is written.
        let mut ucode = Vec::new();
        ucode.extend_from_slice(&fp_instr(
            fp_dst(true, 1, 0, 0xf),
            fp_src0(0, 1, xyzw(), false, 0),
            fp_src(0, 0, xyzw(), false),
            fp_src(0, 0, xyzw(), false),
        ));
        let t = fp_shader(&ucode, 1, false).translate().unwrap();
        assert!(!t.glsl.contains("\n    r0 = "), "{}", t.glsl);
        assert!(t.glsl.contains("ocol0 = r0;"), "{}", t.glsl);

        // Missing end flag: parser hits instructionCount before the end flag.
        let mut ucode = Vec::new();
        ucode.extend_from_slice(&fp_instr(
            fp_dst(false, 1, 0, 0xf),
            fp_src0(0, 1, xyzw(), false, 7),
            fp_src(0, 0, xyzw(), false),
            fp_src(0, 0, xyzw(), false),
        ));
        ucode.extend_from_slice(&fp_instr(0, 0, 0, 0));
        let err = fp_shader(&ucode, 1, false).translate().unwrap_err().to_string();
        assert!(err.contains("before an end flag"), "{err}");
    }

    #[test]
    fn fragment_missing_end_with_exact_ucode_reports_that() {
        let mut ucode = Vec::new();
        ucode.extend_from_slice(&fp_instr(
            fp_dst(false, 1, 0, 0xf),
            fp_src0(0, 1, xyzw(), false, 7),
            fp_src(0, 0, xyzw(), false),
            fp_src(0, 0, xyzw(), false),
        ));
        let err = fp_shader(&ucode, 1, false).translate().unwrap_err().to_string();
        assert!(err.contains("without an end flag"), "{err}");
    }

    #[test]
    fn vertex_cond_update_is_rejected_even_with_a_destination() {
        let shader = vp_shader(&[Vp {
            vec_op: 1,
            dst: 0,
            cond_update: true,
            src: [vp_desc(1, 0, xyzw(), false), 0, 0],
            end: true,
            ..Default::default()
        }]);
        let err = shader.translate().unwrap_err().to_string();
        assert!(err.contains("cond_update"), "{err}");
        assert!(err.contains("instruction 0"), "{err}");
    }

    #[test]
    fn fragment_depth_replace_and_pixel_kill_flags_are_rejected() {
        let nop = fp_instr(fp_dst(true, 0, 0, 0xf), 0, 0, 0);
        // cg_blob layout: byte 52 = depthReplace, byte 53 = pixelKill.
        let mut blob = cg_blob(7004, 1, 8, false, &nop);
        blob[52] = 1;
        let shader = parse_cg_binary(&blob).unwrap();
        assert_eq!(shader.depth_replace, 1);
        let err = shader.translate().unwrap_err().to_string();
        assert!(err.contains("depth_replace"), "{err}");
        assert!(err.contains("not supported"), "{err}");

        let mut blob = cg_blob(7004, 1, 8, false, &nop);
        blob[53] = 1;
        let shader = parse_cg_binary(&blob).unwrap();
        assert_eq!(shader.pixel_kill, 1);
        let err = shader.translate().unwrap_err().to_string();
        assert!(err.contains("pixel-kill"), "{err}");
        assert!(err.contains("KIL"), "{err}");
    }

    #[test]
    fn fragment_precision_clamps_follow_rpcs3_exemptions_and_helpers() {
        // FLR with destination prec = 1 (HALF) is clamped with _pb_f16_32_clamp.
        let mut ucode = Vec::new();
        ucode.extend_from_slice(&fp_instr(
            fp_dst(true, 17, 5, 0xf) | (1 << 22),
            fp_src0(0, 1, xyzw(), false, 7),
            fp_src(0, 0, xyzw(), false),
            fp_src(0, 0, xyzw(), false),
        ));
        let t = fp_shader(&ucode, 1, false).translate().unwrap();
        assert!(t.glsl.contains("vec4 _pb_f16_32_clamp(vec4 val) {"), "{}", t.glsl);
        assert!(t.glsl.contains("    r5 = _pb_f16_32_clamp(floor(r1));"), "{}", t.glsl);

        // MAX with destination prec = 1 (HALF) is exempt from the clamp.
        let mut ucode = Vec::new();
        ucode.extend_from_slice(&fp_instr(
            fp_dst(true, 9, 3, 0xf) | (1 << 22),
            fp_src0(0, 1, xyzw(), false, 7),
            fp_src(0, 2, xyzw(), false),
            fp_src(0, 0, xyzw(), false),
        ));
        let t = fp_shader(&ucode, 1, false).translate().unwrap();
        assert!(t.glsl.contains("    r3 = max(r1, r2);"), "{}", t.glsl);
        assert!(!t.glsl.contains("_pb_f16_32_clamp"), "{}", t.glsl);

        // FIXED12 destination prec = 2 uses _pb_precision_clamp(-2, 2).
        let mut ucode = Vec::new();
        ucode.extend_from_slice(&fp_instr(
            fp_dst(true, 1, 3, 0xf) | (2 << 22),
            fp_src0(0, 1, xyzw(), false, 7),
            fp_src(0, 0, xyzw(), false),
            fp_src(0, 0, xyzw(), false),
        ));
        let t = fp_shader(&ucode, 1, false).translate().unwrap();
        assert!(
            t.glsl.contains("vec4 _pb_precision_clamp(vec4 x, float lo, float hi) {"),
            "{}",
            t.glsl
        );
        assert!(t.glsl.contains("    r3 = _pb_precision_clamp(r1, -2.0, 2.0);"), "{}", t.glsl);

        // HALF source modifier (prec_mod[0] = 1) uses _pb_f16_quantize.
        let mut ucode = Vec::new();
        ucode.extend_from_slice(&fp_instr(
            fp_dst(true, 1, 3, 0xf),
            fp_src0(0, 1, xyzw(), false, 7),
            fp_src(0, 0, xyzw(), false) | (1 << 19),
            fp_src(0, 0, xyzw(), false),
        ));
        let t = fp_shader(&ucode, 1, false).translate().unwrap();
        assert!(t.glsl.contains("vec4 _pb_f16_quantize(vec4 val) {"), "{}", t.glsl);
        assert!(t.glsl.contains("    r3 = _pb_f16_quantize(r1);"), "{}", t.glsl);
    }
}
