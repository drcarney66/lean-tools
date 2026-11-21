//! Multi-part Lean 4 compacted region (`.olean`, `.olean.server`, `.olean.private`, `.ir`, `.ir.sig`) parser.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

pub const HEADER_BYTES: usize = 96;
pub const MAX_CTOR_TAG: u8 = 243;
pub const TAG_ARRAY: u8 = 246;
pub const TAG_SCALAR_ARRAY: u8 = 248;
pub const TAG_STRING: u8 = 249;
pub const TAG_MPZ: u8 = 250;
pub const TAG_THUNK: u8 = 251;
pub const TAG_TASK: u8 = 252;

#[derive(Clone, Debug)]
pub struct FileHeader {
  pub version: u8,
  pub flags: u8,
  pub lean_version: String,
  pub git_hash: String,
  pub base: u64,
  pub root: u64,
}

#[derive(Clone, Debug)]
pub enum ObjBody {
  Ctor {
    ptr_words: Vec<u64>,
    scalar_bytes: Vec<u8>,
  },
  Array {
    size: u64,
    elems: Vec<u64>,
  },
  ScalarArray {
    size: u64,
    elem_size: u8,
  },
  String {
    utf8: Vec<u8>,
  },
  Mpz {
    signed_limbs: i32,
    limbs: Vec<u64>,
  },
  Thunk,
  Task,
}

#[derive(Clone, Debug)]
pub struct RegionObj {
  pub byte_off: u32,
  pub byte_len: u32,
  pub other: u8,
  pub tag: u8,
  pub body: ObjBody,
}

#[derive(Clone, Debug)]
pub struct RegionPart {
  pub kind: String,
  pub file_path: String,
  pub bytes: Vec<u8>,
  pub header: FileHeader,
  pub objects: Vec<RegionObj>,
  pub word_to_obj: Vec<i32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ObjRef {
  pub part: usize,
  pub idx: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PtrTarget {
  Scalar(u64),
  Null,
  Obj(ObjRef),
  SigEmptyArray,
  Unknown(u64),
}

pub struct MultiRegion {
  pub parts: Vec<RegionPart>,
}

#[inline]
fn u16_at(b: &[u8], o: usize) -> Option<u16> {
  Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?))
}

#[inline]
fn i32_at(b: &[u8], o: usize) -> Option<i32> {
  Some(i32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}

#[inline]
pub fn u64_at(b: &[u8], o: usize) -> Option<u64> {
  Some(u64::from_le_bytes(b.get(o..o + 8)?.try_into().ok()?))
}

fn c_str_trimmed(slice: &[u8]) -> String {
  let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
  String::from_utf8_lossy(&slice[..end]).into_owned()
}

pub fn parse_part(kind: impl Into<String>, file_path: impl Into<String>, bytes: Vec<u8>) -> Result<RegionPart, String> {
  let kind = kind.into();
  let file_path = file_path.into();
  if bytes.len() < HEADER_BYTES {
    return Err(format!("{file_path}: too small ({} bytes)", bytes.len()));
  }
  if !bytes.len().is_multiple_of(8) {
    return Err(format!("{file_path}: length {} is not a multiple of 8", bytes.len()));
  }
  if &bytes[0..5] != b"olean" {
    return Err(format!("{file_path}: missing 'olean' magic"));
  }
  let version = bytes[5];
  if version != 2 {
    return Err(format!("{file_path}: unsupported olean format version {version}"));
  }
  let flags = bytes[6];
  let lean_version = c_str_trimmed(&bytes[7..40]);
  let git_hash = c_str_trimmed(&bytes[40..80]);
  let base = u64_at(&bytes, 80).ok_or("header base")?;
  let root = u64_at(&bytes, 88).ok_or("header root")?;

  let header = FileHeader {
    version,
    flags,
    lean_version,
    git_hash,
    base,
    root,
  };

  let total_words = bytes.len() / 8;
  let mut word_to_obj = vec![-1i32; total_words];
  let mut objects = Vec::new();

  let mut w = HEADER_WORDS;
  while w < total_words {
    let o = w * 8;
    let _rc = i32_at(&bytes, o).ok_or_else(|| format!("{file_path}: truncated rc at {o:#x}"))?;
    let cs_sz = u16_at(&bytes, o + 4).ok_or_else(|| format!("{file_path}: truncated cs_sz at {o:#x}"))?;
    let other = bytes[o + 6];
    let tag = bytes[o + 7];

    let (words, body) = match tag {
      0..=MAX_CTOR_TAG => {
        let n_ptrs = usize::from(other);
        let raw_sz = usize::from(cs_sz).max(8 + 8 * n_ptrs);
        let words = raw_sz.div_ceil(8);
        if w + words > total_words {
          return Err(format!("{file_path}: ctor at {o:#x} overflows file"));
        }
        let mut ptr_words = Vec::with_capacity(n_ptrs);
        for k in 0..n_ptrs {
          ptr_words.push(u64_at(&bytes, o + 8 + 8 * k).ok_or("ctor ptr")?);
        }
        let sc_start = o + 8 + 8 * n_ptrs;
        let sc_end = o + raw_sz;
        let scalar_bytes = bytes[sc_start..sc_end].to_vec();
        (words, ObjBody::Ctor { ptr_words, scalar_bytes })
      }
      TAG_ARRAY => {
        let len_u64 = u64_at(&bytes, o + 8).ok_or("array len")?;
        let _cap = u64_at(&bytes, o + 16).ok_or("array cap")?;
        let len = usize::try_from(len_u64).map_err(|_| "array len overflow")?;
        let words = len.checked_add(3).ok_or("array words overflow")?;
        if w + words > total_words {
          return Err(format!("{file_path}: array at {o:#x} overflows file"));
        }
        let mut elems = Vec::with_capacity(len);
        for k in 0..len {
          elems.push(u64_at(&bytes, o + 24 + 8 * k).ok_or("array elem")?);
        }
        (
          words,
          ObjBody::Array {
            size: len_u64,
            elems,
          },
        )
      }
      TAG_SCALAR_ARRAY => {
        let len_u64 = u64_at(&bytes, o + 8).ok_or("sarray len")?;
        let _cap = u64_at(&bytes, o + 16).ok_or("sarray cap")?;
        let len = usize::try_from(len_u64).map_err(|_| "sarray len overflow")?;
        let elem_sz = usize::from(other.max(1));
        let byte_len = len.checked_mul(elem_sz).ok_or("sarray byte len overflow")?;
        let words = byte_len.div_ceil(8).checked_add(3).ok_or("sarray words overflow")?;
        if w + words > total_words {
          return Err(format!("{file_path}: sarray at {o:#x} overflows file"));
        }
        (
          words,
          ObjBody::ScalarArray {
            size: len_u64,
            elem_size: other.max(1),
          },
        )
      }
      TAG_STRING => {
        let sz_u64 = u64_at(&bytes, o + 8).ok_or("string sz")?;
        let _cap = u64_at(&bytes, o + 16).ok_or("string cap")?;
        let _char_len = u64_at(&bytes, o + 24).ok_or("string char_len")?;
        let sz = usize::try_from(sz_u64).map_err(|_| "string sz overflow")?;
        let words = sz.div_ceil(8).checked_add(4).ok_or("string words overflow")?;
        if w + words > total_words {
          return Err(format!("{file_path}: string at {o:#x} overflows file"));
        }
        let utf8_len = sz.saturating_sub(1);
        let utf8 = bytes[o + 32..o + 32 + utf8_len].to_vec();
        (words, ObjBody::String { utf8 })
      }
      TAG_MPZ => {
        let _capacity = i32_at(&bytes, o + 8).ok_or("mpz alloc")?;
        let signed_limbs = i32_at(&bytes, o + 12).ok_or("mpz limbs")?;
        let data_ptr = u64_at(&bytes, o + 16).ok_or("mpz data_ptr")?;
        let n_limbs = signed_limbs.unsigned_abs() as usize;
        let words = n_limbs.checked_add(3).ok_or("mpz words overflow")?;
        if w + words > total_words {
          return Err(format!("{file_path}: mpz at {o:#x} overflows file"));
        }
        let mut limbs = Vec::with_capacity(n_limbs);
        let limb_off = if data_ptr >= base && (data_ptr - base) as usize + n_limbs * 8 <= bytes.len() {
          (data_ptr - base) as usize
        } else {
          o + 24
        };
        for k in 0..n_limbs {
          limbs.push(u64_at(&bytes, limb_off + 8 * k).ok_or("mpz limb")?);
        }
        (
          words,
          ObjBody::Mpz {
            signed_limbs,
            limbs,
          },
        )
      }
      TAG_THUNK => {
        if w + 3 > total_words {
          return Err(format!("{file_path}: thunk at {o:#x} overflows file"));
        }
        (3, ObjBody::Thunk)
      }
      TAG_TASK => {
        if w + 3 > total_words {
          return Err(format!("{file_path}: task at {o:#x} overflows file"));
        }
        (3, ObjBody::Task)
      }
      other_tag => {
        return Err(format!("{file_path}: unknown tag {other_tag} at offset {o:#x}"));
      }
    };

    let idx = objects.len();
    word_to_obj[w] = idx as i32;
    objects.push(RegionObj {
      byte_off: o as u32,
      byte_len: (words * 8) as u32,
      other,
      tag,
      body,
    });
    w += words;
  }

  if w != total_words {
    return Err(format!(
      "{file_path}: scan ended at word {w} != total {total_words}"
    ));
  }

  Ok(RegionPart {
    kind,
    file_path,
    bytes,
    header,
    objects,
    word_to_obj,
  })
}

const HEADER_WORDS: usize = HEADER_BYTES / 8;

impl MultiRegion {
  pub fn load_files(specs: &[(&str, &Path)]) -> Result<Self, String> {
    let mut parts = Vec::with_capacity(specs.len());
    for &(kind, path) in specs {
      let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
      parts.push(parse_part(kind, path.display().to_string(), bytes)?);
    }
    Ok(Self { parts })
  }

  pub fn obj(&self, r: ObjRef) -> Option<&RegionObj> {
    self.parts.get(r.part)?.objects.get(r.idx)
  }

  pub fn resolve(&self, p: u64) -> PtrTarget {
    if p & 1 == 1 {
      return PtrTarget::Scalar(p >> 1);
    }
    if p == 0 {
      return PtrTarget::Null;
    }
    for (part_idx, part) in self.parts.iter().enumerate().rev() {
      let base = part.header.base;
      let len = part.bytes.len() as u64;
      if p >= base && p - base < len {
        let off = (p - base) as usize;
        if off.is_multiple_of(8)
          && let Some(&obj_idx) = part.word_to_obj.get(off / 8)
          && obj_idx >= 0
        {
          return PtrTarget::Obj(ObjRef {
            part: part_idx,
            idx: obj_idx as usize,
          });
        }
        return PtrTarget::Unknown(p);
      }
    }
    if self.parts.len() == 1 {
      let base = self.parts[0].header.base;
      if base >= 0x10000 && p == base - 0x10000 + 96 {
        return PtrTarget::SigEmptyArray;
      }
    }
    PtrTarget::Unknown(p)
  }

  pub fn root_ref(&self, part_idx: usize) -> Option<ObjRef> {
    let root = self.parts.get(part_idx)?.header.root;
    match self.resolve(root) {
      PtrTarget::Obj(r) => Some(r),
      _ => None,
    }
  }

  pub fn ctor_fields(&self, r: ObjRef) -> Option<(u8, &[u64], &[u8])> {
    let obj = self.obj(r)?;
    match &obj.body {
      ObjBody::Ctor { ptr_words, scalar_bytes } => Some((obj.tag, ptr_words, scalar_bytes)),
      _ => None,
    }
  }

  pub fn array_elems(&self, p: u64) -> Option<Vec<u64>> {
    match self.resolve(p) {
      PtrTarget::SigEmptyArray => Some(Vec::new()),
      PtrTarget::Obj(r) => match &self.obj(r)?.body {
        ObjBody::Array { elems, .. } => Some(elems.clone()),
        _ => None,
      },
      _ => None,
    }
  }

  pub fn decode_string(&self, p: u64) -> Option<String> {
    match self.resolve(p) {
      PtrTarget::Obj(r) => match &self.obj(r)?.body {
        ObjBody::String { utf8 } => Some(String::from_utf8_lossy(utf8).into_owned()),
        _ => None,
      },
      _ => None,
    }
  }

  pub fn decode_nat_str(&self, p: u64) -> Option<String> {
    match self.resolve(p) {
      PtrTarget::Scalar(n) => Some(n.to_string()),
      PtrTarget::Obj(r) => match &self.obj(r)?.body {
        ObjBody::Mpz { signed_limbs, limbs } => {
          let dec = limbs_to_decimal(limbs);
          if *signed_limbs < 0 && dec != "0" {
            Some(format!("-{dec}"))
          } else {
            Some(dec)
          }
        }
        _ => None,
      },
      _ => None,
    }
  }

  pub fn decode_name(&self, p: u64, cache: &mut HashMap<ObjRef, String>) -> Option<String> {
    match self.resolve(p) {
      PtrTarget::Scalar(0) => Some(String::new()),
      PtrTarget::Obj(r) => {
        if let Some(known) = cache.get(&r) {
          return Some(known.clone());
        }
        let mut stack = vec![r];
        let mut visiting = HashSet::new();
        visiting.insert(r);
        while let Some(&cur) = stack.last() {
          if cache.contains_key(&cur) {
            visiting.remove(&cur);
            stack.pop();
            continue;
          }
          let (tag, ptrs, _) = self.ctor_fields(cur)?;
          if ptrs.len() != 2 || (tag != 1 && tag != 2) {
            return None;
          }
          let pre_name = match self.resolve(ptrs[0]) {
            PtrTarget::Scalar(0) => Some(String::new()),
            PtrTarget::Obj(pr) => {
              if let Some(known) = cache.get(&pr) {
                Some(known.clone())
              } else {
                if !visiting.insert(pr) {
                  return None;
                }
                stack.push(pr);
                None
              }
            }
            _ => return None,
          };
          let Some(pre) = pre_name else {
            continue;
          };
          let part = if tag == 1 {
            self.decode_string(ptrs[1])?
          } else {
            self.decode_nat_str(ptrs[1])?
          };
          let full = if pre.is_empty() {
            part
          } else {
            format!("{pre}.{part}")
          };
          cache.insert(cur, full);
          visiting.remove(&cur);
          stack.pop();
        }
        cache.get(&r).cloned()
      }
      _ => None,
    }
  }
}

pub fn limbs_to_decimal(limbs: &[u64]) -> String {
  if limbs.is_empty() || limbs.iter().all(|&x| x == 0) {
    return "0".to_string();
  }
  let mut digits: Vec<u32> = Vec::new();
  for &limb in limbs.iter().rev() {
    let mut carry = u128::from(limb);
    for d in &mut digits {
      let cur = (u128::from(*d) << 64) + carry;
      *d = (cur % 1_000_000_000) as u32;
      carry = cur / 1_000_000_000;
    }
    while carry > 0 {
      digits.push((carry % 1_000_000_000) as u32);
      carry /= 1_000_000_000;
    }
  }
  let mut out = digits.last().copied().unwrap_or(0).to_string();
  for &d in digits.iter().rev().skip(1) {
    use std::fmt::Write as _;
    let _ = write!(out, "{d:09}");
  }
  out
}

#[cfg(test)]
mod tests {
  use super::*;

  fn hdr_word(size: u16, other: u8, tag: u8) -> u64 {
    (u64::from(size) << 32) | (u64::from(other) << 48) | (u64::from(tag) << 56)
  }

  #[test]
  fn mpz_decimal_conversion() {
    assert_eq!(limbs_to_decimal(&[]), "0");
    assert_eq!(limbs_to_decimal(&[42]), "42");
    assert_eq!(limbs_to_decimal(&[0, 1]), "18446744073709551616");
  }

  #[test]
  fn parse_synthetic_region_exact_bytes() {
    let base: u64 = 0x1000_0000;
    let mut words = vec![0u64; 12];
    // String "Foo" at word 12 (off 96): 4 hdr words + 1 payload word = 5 words
    let str_ptr = base + 96;
    words.push(hdr_word(0, 0, TAG_STRING));
    words.push(4);
    words.push(4);
    words.push(3);
    words.push(u64::from_le_bytes(*b"Foo\0\0\0\0\0"));
    // Name.str .anonymous "Foo" at word 17 (off 136): 4 words (hdr + pre + str + hash)
    let name_ptr = base + 17 * 8;
    words.push(hdr_word(32, 2, 1));
    words.push(1); // anonymous
    words.push(str_ptr);
    words.push(0xDEAD_BEEF);
    // Name.num (Name.str .anonymous "Foo") 7 at word 21 (off 168): 4 words
    let num_name_ptr = base + 21 * 8;
    words.push(hdr_word(32, 2, 2));
    words.push(name_ptr);
    words.push((7 << 1) | 1);
    words.push(0xCAFE_BABE);
    // Array [num_name_ptr] at word 25 (off 200): 4 words
    let arr_ptr = base + 25 * 8;
    words.push(hdr_word(0, 0, TAG_ARRAY));
    words.push(1);
    words.push(1);
    words.push(num_name_ptr);

    let mut bytes = Vec::with_capacity(words.len() * 8);
    for w in words {
      bytes.extend_from_slice(&w.to_le_bytes());
    }
    bytes[..7].copy_from_slice(b"olean\x02\x01");
    bytes[7..13].copy_from_slice(b"4.35.0");
    bytes[80..88].copy_from_slice(&base.to_le_bytes());
    bytes[88..96].copy_from_slice(&arr_ptr.to_le_bytes());

    let part = parse_part("olean", "synthetic.olean", bytes.clone()).unwrap();
    let covered: usize = part.objects.iter().map(|o| o.byte_len as usize).sum();
    assert_eq!(HEADER_BYTES + covered, bytes.len());
    let reg = MultiRegion { parts: vec![part] };
    let elems = reg.array_elems(arr_ptr).unwrap();
    assert_eq!(elems, vec![num_name_ptr]);
    let mut cache = HashMap::new();
    assert_eq!(reg.decode_name(name_ptr, &mut cache).as_deref(), Some("Foo"));
    assert_eq!(reg.decode_name(num_name_ptr, &mut cache).as_deref(), Some("Foo.7"));
  }
}
