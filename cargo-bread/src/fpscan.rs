//! Instructions the readers' FPU lacks. Every supported reader is a SAMA5D3: a Cortex-A5 with a
//! VFPv4-D16 FPU, no NEON and no d16-d31, where either stops the app with SIGILL. This decodes
//! a program's code (ARM and Thumb, by the ELF's mapping symbols) for Advanced SIMD (NEON)
//! instructions and VFP instructions naming d16-d31.
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Neon, HighD }

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self { Kind::Neon => "NEON", Kind::HighD => "d16-d31" })
    }
}

#[derive(Debug)]
pub struct Finding {
    pub addr: u32,
    pub kind: Kind,
    /// Where it is (see `place`): "._mainloop in ring_core_0_17_14__x25519_NEON".
    pub function: Option<String>,
}

#[derive(Debug)]
pub struct Report {
    /// What the reader would stop on, in address order.
    pub findings: Vec<Finding>,
    /// Instructions let through: the unwinder's and the app's `checked-simd` functions.
    pub allowed: usize,
    /// It had a symbol table: modes and data were told apart, and functions named.
    pub symbols: bool,
}

const BX_LR: u32 = 0xE12F_FF1E;

/// Scans ELF, letting through functions whose names match one of ALLOWED (`*` matches anything).
pub fn scan(elf: &[u8], allowed: &[String]) -> Result<Report, String> {
    let e = Elf::parse(elf)?;
    let symbols = e.symbols();
    let mut report = Report { findings: Vec::new(), allowed: 0, symbols: !symbols.is_empty() };
    for (index, section) in e.sections.iter().enumerate() {
        // Executable code: SHT_PROGBITS with SHF_EXECINSTR.
        if section.kind != 1 || section.flags & 4 == 0 { continue; }
        let code = elf.get(section.offset as usize..(section.offset + section.size) as usize).ok_or("a section runs past the file")?;
        // Mapping symbols mark where ARM code ($a), Thumb code ($t) and data ($d) begin.
        let mut marks: Vec<(u32, u8)> = symbols.iter().filter(|s| s.section as usize == index)
            .filter_map(|s| match s.name.as_bytes() { [b'$', m @ (b'a' | b't' | b'd'), ..] if s.name.len() == 2 || s.name.as_bytes()[2] == b'.' => Some((s.value, *m)), _ => None })
            .collect();
        marks.sort();
        // Functions and labels (assembly's are often untyped, or functions of size 0).
        let mut places: Vec<Place> = symbols.iter()
            .filter(|s| s.section as usize == index && (s.kind == 0 || s.kind == 2) && !s.name.is_empty() && !s.name.starts_with('$'))
            .map(|s| Place { addr: s.value & !1, size: s.size, function: s.kind == 2, name: s.name }).collect();
        places.sort_by_key(|p| p.addr);
        if marks.first().is_none_or(|m| m.0 > section.addr) { marks.insert(0, (section.addr, b'a')); }
        for (i, &(start, mode)) in marks.iter().enumerate() {
            let end = marks.get(i + 1).map_or(section.addr + section.size, |m| m.0).min(section.addr + section.size);
            let mut at = start.max(section.addr);
            while at < end {
                let off = (at - section.addr) as usize;
                let half = |o: usize| code.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as u32);
                let (word, len, thumb) = match mode {
                    b'd' => break,
                    b't' => match half(off) {
                        Some(h) if h >> 11 >= 0b11101 => match half(off + 2) { Some(l) => (h << 16 | l, 4, true), None => break },
                        Some(_) => { at += 2; continue }
                        None => break,
                    },
                    _ => match code.get(off..off + 4) { Some(b) => (u32::from_le_bytes([b[0], b[1], b[2], b[3]]), 4, false), None => break },
                };
                if let Some(kind) = classify(word, thumb) {
                    let next = code.get(off + 4..off + 8).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                    let names = place(&places, at);
                    if (!thumb && is_unwinder_vfp(word, next)) || names.iter().any(|n| allowed.iter().any(|p| glob(p, n))) {
                        report.allowed += 1;
                    } else {
                        let function = match names[..] {
                            [] => None,
                            [only] => Some(only.to_string()),
                            [label, .., function] => Some(format!("{label} in {function}")),
                        };
                        report.findings.push(Finding { addr: at, kind, function });
                    }
                }
                at += len;
            }
        }
    }
    Ok(report)
}

struct Place<'a> { addr: u32, size: u32, function: bool, name: &'a str }

/// The names ADDR is under, innermost first: the labels before it back to the function they're
/// in (assembly's local loop labels, as ring's `._mainloop`), or the function holding it. A
/// symbol with a size bounds it: one that ended before ADDR means nothing earlier holds it.
fn place<'a>(places: &[Place<'a>], addr: u32) -> Vec<&'a str> {
    let mut names = Vec::new();
    for p in places[..places.partition_point(|p| p.addr <= addr)].iter().rev().take(512) {
        if p.size > 0 {
            if addr < p.addr + p.size { names.push(p.name); }
            break;
        }
        if !names.contains(&p.name) { names.push(p.name); }
        if p.function { break; }
    }
    names
}

/// The unwinder's save or restore of d16-d31 (`vstmia`/`vldmia r0, {d16-d31}` then `bx lr`, in
/// LLVM's libunwind and libgcc alike): only called for a frame that saved those registers.
fn is_unwinder_vfp(word: u32, next: Option<u32>) -> bool {
    word & 0x0FEF_FFFF == 0x0CC0_0B20 && word >> 28 == 0xE && next == Some(BX_LR)
}

/// What an instruction needs beyond VFPv4-D16: an A32 word, or a 32-bit T32 one (first
/// halfword high).
pub fn classify(word: u32, thumb: bool) -> Option<Kind> {
    if thumb {
        if word >> 29 == 0b111 && (word >> 24) & 0xF == 0xF { return Some(Kind::Neon); }      // 111U 1111: data processing
        if word >> 24 == 0xF9 && word & (1 << 20) == 0 { return Some(Kind::Neon); }           // element and structure loads, stores
        if word >> 28 != 0xE { return None; }
        return vfp(word);                                                                       // T32 VFP is A32's, condition 1110
    }
    if word >> 28 == 0xF {
        if word >> 25 == 0b111_1001 { return Some(Kind::Neon); }
        if word >> 24 == 0xF4 && word & (1 << 20) == 0 { return Some(Kind::Neon); }
        return None;
    }
    vfp(word)
}

/// A conditional coprocessor 10/11 instruction (VFP, or the NEON transfers sharing its space).
fn vfp(w: u32) -> Option<Kind> {
    let bit = |n: u32| (w >> n) & 1;
    let cp = (w >> 8) & 0xF;
    if cp != 10 && cp != 11 { return None; }
    let double = cp == 11;
    let high = |b: u32| (b == 1).then_some(Kind::HighD);
    match (w >> 24) & 0xF {
        0xC | 0xD => {
            if (w >> 21) & 0x7F == 0b110_0010 { return if double { high(bit(5)) } else { None }; }   // VMOV two core <-> Dm
            if (w >> 21) & 0x7F == 0b110_0000 || !double { return None; }
            let first = bit(22) << 4 | (w >> 12) & 0xF;
            let count = if bit(24) == 1 && bit(21) == 0 { 1 } else { (w & 0xFF) / 2 };           // VLDR/VSTR, or VLDM/VSTM/VPUSH/VPOP
            // A range past d31 is no instruction: data read as code.
            if count == 0 || count > 16 || first + count > 32 { return None; }
            (first + count > 16).then_some(Kind::HighD)
        }
        0xE if bit(4) == 0 => {
            let sz = bit(8);
            let (d, n, m) = (bit(22), bit(7), bit(5));
            if !(bit(23) == 1 && (w >> 20) & 3 == 3) { return if sz == 1 { high(d | n | m) } else { None }; }
            if bit(6) == 0 { return if sz == 1 { high(d) } else { None }; }                    // VMOV immediate
            match (w >> 16) & 0xF {
                0b0111 => high(if sz == 0 { d } else { m }),                                       // VCVT between double and single
                0b1000 | 0b1010 | 0b1011 | 0b1110 | 0b1111 => if sz == 1 { high(d) } else { None },  // to floating point; fixed point
                0b1100 | 0b1101 => if sz == 1 { high(m) } else { None },                          // to integer
                0b0101 => if sz == 1 { high(d) } else { None },                                   // compare with zero
                _ => if sz == 1 { high(d | m) } else { None },
            }
        }
        0xE if double => {
            // Core <-> scalar: 32-bit lanes are VFP; VDUP and 8- and 16-bit lanes are NEON.
            if bit(23) == 1 || bit(22) == 1 || (w >> 5) & 3 != 0 { return Some(Kind::Neon); }
            high(bit(7))
        }
        _ => None,
    }
}

fn glob(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or("");
    let Some(mut rest) = name.strip_prefix(first) else { return false };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else { return rest.is_empty() };
    for part in middle {
        match rest.find(part) { Some(i) => rest = &rest[i + part.len()..], None => return false }
    }
    rest.len() >= last.len() && rest.ends_with(last)
}

struct Section { kind: u32, flags: u32, addr: u32, offset: u32, size: u32, link: u32 }
struct Symbol<'a> { name: &'a str, value: u32, size: u32, kind: u8, section: u16 }
struct Elf<'a> { data: &'a [u8], sections: Vec<Section> }

impl<'a> Elf<'a> {
    fn parse(data: &'a [u8]) -> Result<Elf<'a>, String> {
        let u16_at = |o: usize| data.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as u32).ok_or("truncated ELF");
        let u32_at = |o: usize| data.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or("truncated ELF");
        let (shoff, shentsize, shnum) = (u32_at(0x20)? as usize, u16_at(0x2E)? as usize, u16_at(0x30)? as usize);
        if shnum == 0 { return Err("no section headers to find the code by".into()); }
        let mut sections = Vec::new();
        for i in 0..shnum {
            let o = shoff + i * shentsize;
            sections.push(Section { kind: u32_at(o + 4)?, flags: u32_at(o + 8)?, addr: u32_at(o + 12)?, offset: u32_at(o + 16)?,
                size: u32_at(o + 20)?, link: u32_at(o + 24)? });
        }
        Ok(Elf { data, sections })
    }

    /// The .symtab's symbols (none once stripped).
    fn symbols(&self) -> Vec<Symbol<'a>> {
        let mut out = Vec::new();
        let data = self.data;
        for s in self.sections.iter().filter(|s| s.kind == 2) {
            let Some(strtab) = self.sections.get(s.link as usize) else { continue };
            let Some(table) = data.get(s.offset as usize..(s.offset + s.size) as usize) else { continue };
            for e in table.chunks_exact(16) {
                let word = |o: usize| u32::from_le_bytes([e[o], e[o + 1], e[o + 2], e[o + 3]]);
                let start = (strtab.offset + word(0)) as usize;
                let Some(bytes) = data.get(start..(strtab.offset + strtab.size) as usize) else { continue };
                let name = std::str::from_utf8(&bytes[..bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len())]).unwrap_or("");
                out.push(Symbol { name, value: word(4), size: word(8), kind: e[12] & 0xF, section: u16::from_le_bytes([e[14], e[15]]) });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Words assembled by arm-linux-gnueabihf-as.
    #[test]
    fn arm_vfp_in_d0_to_d15_is_fine() {
        for w in [
            0xEE300B01, // vadd.f64 d0, d0, d1
            0xEEB70BC0, // vcvt.f32.f64 s0, d0
            0xEEB70AC0, // vcvt.f64.f32 d0, s0
            0xEEB80BC0, // vcvt.f64.s32 d0, s0
            0xEEBD0BC0, // vcvt.s32.f64 s0, d0
            0xEEFD7BC7, // vcvt.s32.f64 s15, d7: there the D bit is a single's low bit
            0xEEB77AE7, // vcvt.f64.f32 d7, s15: and there M is
            0xED900B00, // vldr d0, [r0]
            0xEC900B20, // vldmia r0, {d0-d15}
            0xED2D8B10, // vpush {d8-d15}
            0xEC410B10, // vmov d0, r0, r1
            0xEE000B10, // vmov.32 d0[0], r0
            0xEE100B10, // vmov.32 r0, d0[0]
            0xEEF1FA10, // vmrs APSR_nzcv, fpscr
            0xEEB00B00, // vmov.f64 d0, #2.0
            0xEE070A90, // vmov s15, r0
            0xEEA10B02, // vfma.f64 d0, d1, d2
            0xEEB50B40, // vcmp.f64 d0, #0.0
            0xF5D0F000, // pld [r0]
        ] {
            assert_eq!(classify(w, false), None, "{w:#010x}");
        }
    }

    #[test]
    fn arm_d16_to_d31_and_neon_are_found() {
        for (w, kind) in [
            (0xEE710BA1, Kind::HighD),  // vadd.f64 d16, d17, d17
            (0xEE300B21, Kind::HighD),  // vadd.f64 d0, d0, d17
            (0xEEF70AC0, Kind::HighD),  // vcvt.f64.f32 d16, s0
            (0xEEB70BE0, Kind::HighD),  // vcvt.f32.f64 s0, d16
            (0xEEFD7BE0, Kind::HighD),  // vcvt.s32.f64 s15, d16
            (0xEDD00B00, Kind::HighD),  // vldr d16, [r0]
            (0xECD00B20, Kind::HighD),  // vldmia r0, {d16-d31}
            (0xECC00B20, Kind::HighD),  // vstmia r0, {d16-d31}
            (0xEC908B12, Kind::HighD),  // vldmia r0, {d8-d16}
            (0xEC410B30, Kind::HighD),  // vmov d16, r0, r1
            (0xEE000B90, Kind::HighD),  // vmov.32 d16[0], r0
            (0xEE100B90, Kind::HighD),  // vmov.32 r0, d16[0]
            (0xEEF50B40, Kind::HighD),  // vcmp.f64 d16, #0.0
            (0xEEF00B00, Kind::HighD),  // vmov.f64 d16, #2.0
            (0xEE800B10, Kind::Neon),   // vdup.32 d0, r0
            (0xEE400B10, Kind::Neon),   // vmov.8 d0[0], r0
            (0xEED00B10, Kind::Neon),   // vmov.u8 r0, d0[0]
            (0xF2000D00, Kind::Neon),   // vadd.f32 d0, d0, d0
            (0xF2200110, Kind::Neon),   // vorr d0, d0, d0
            (0xF420070F, Kind::Neon),   // vld1.8 {d0}, [r0]
        ] {
            assert_eq!(classify(w, false), Some(kind), "{w:#010x}");
        }
        assert_eq!(classify(0x0CA30B3E, false), None, "a range past d31 is data");
    }

    #[test]
    fn thumb_encodings() {
        assert_eq!(classify(0xEE300B01, true), None);              // vadd.f64 d0, d0, d1
        assert_eq!(classify(0xEE710BA1, true), Some(Kind::HighD)); // vadd.f64 d16, d17, d17
        assert_eq!(classify(0xEE000B90, true), Some(Kind::HighD)); // vmov.32 d16[0], r0
        assert_eq!(classify(0xEF000D00, true), Some(Kind::Neon));  // vadd.f32 d0, d0, d0
        assert_eq!(classify(0xFF000D10, true), Some(Kind::Neon));  // vmul.f32 d0, d0, d0
        assert_eq!(classify(0xF920070F, true), Some(Kind::Neon));  // vld1.8 {d0}, [r0]
        assert_eq!(classify(0xF8D00004, true), None);              // ldr.w r0, [r0, #4]
    }

    #[test]
    fn the_unwinders_save_and_restore_are_let_through() {
        assert!(is_unwinder_vfp(0xECD00B20, Some(BX_LR)));  // vldmia r0, {d16-d31}; bx lr
        assert!(is_unwinder_vfp(0xECC00B20, Some(BX_LR)));  // vstmia r0, {d16-d31}; bx lr
        assert!(!is_unwinder_vfp(0xECD00B20, Some(0)));
        assert!(!is_unwinder_vfp(0xECD10B20, Some(BX_LR))); // r1
    }

    #[test]
    fn places_without_sizes_are_found_by_the_symbols_before_them() {
        let p = |addr, size, function, name| Place { addr, size, function, name };
        let places = [
            p(0x100, 0x40, true, "rust_fn"),
            p(0x200, 0, true, "ring_core_0_17_14__x25519_NEON"),
            p(0x240, 0, false, "._mainloop"),
            p(0x300, 0, false, "_bsaes_encrypt8_bitslice"),
            p(0x400, 0x10, true, "sized"),
        ];
        assert_eq!(place(&places, 0x110), ["rust_fn"]);
        assert!(place(&places, 0x150).is_empty(), "past a sized function's end");
        assert_eq!(place(&places, 0x210), ["ring_core_0_17_14__x25519_NEON"]);
        assert_eq!(place(&places, 0x250), ["._mainloop", "ring_core_0_17_14__x25519_NEON"]);
        assert_eq!(place(&places, 0x310), ["_bsaes_encrypt8_bitslice", "._mainloop", "ring_core_0_17_14__x25519_NEON"]);
        assert!(place(&places, 0x420).is_empty());
        assert!(place(&places, 0x50).is_empty());
    }

    #[test]
    fn globs() {
        assert!(glob("ring_core_*_neon", "ring_core_0_17_14__ChaCha20_ctr32_neon"));
        assert!(glob("*neon*", "x_neon_y") && glob("exact", "exact") && glob("*", "anything"));
        assert!(!glob("ring_*", "other") && !glob("a*b", "ab_c") && !glob("exact", "exactly"));
    }
}
