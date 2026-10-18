//! SBE frame layout validation and exact decimal decoding.

use anyhow::Result;
use rust_decimal::Decimal;

fn u16_at(b: &[u8], o: usize) -> usize {
    u16::from_le_bytes(b[o..o + 2].try_into().unwrap()) as usize
}

pub(super) fn i64_at(b: &[u8], o: usize) -> i64 {
    i64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

#[derive(Clone, Copy)]
pub struct Layout {
    pub template: u16,
    pub block: usize,
    pub symbol: usize,
    pub group1: usize,
    pub count1: usize,
    pub stride1: usize,
    pub group2: usize,
    pub count2: usize,
    pub stride2: usize,
}

pub fn validate(b: &[u8]) -> Option<Layout> {
    if b.len() < 8 {
        return None;
    }
    let block = u16_at(b, 0);
    let template = u16_at(b, 2) as u16;
    if u16_at(b, 4) != 1 || u16_at(b, 6) != 0 || b.len() < 8 + block + 1 {
        return None;
    }
    let mut l = Layout {
        template,
        block,
        symbol: 8 + block,
        group1: 0,
        count1: 0,
        stride1: 0,
        group2: 0,
        count2: 0,
        stride2: 0,
    };
    match template {
        10001 => {
            if block < 50 {
                return None;
            }
        }
        10003 => {
            if block < 26 {
                return None;
            }
            for group in 0..2 {
                let o = l.symbol;
                if b.len() - o < 4 {
                    return None;
                }
                let stride = u16_at(b, o);
                let count = u16_at(b, o + 2);
                if stride < 16 || count > 5000 || stride * count > b.len() - o - 4 {
                    return None;
                }
                if group == 0 {
                    l.group1 = o + 4;
                    l.count1 = count;
                    l.stride1 = stride;
                } else {
                    l.group2 = o + 4;
                    l.count2 = count;
                    l.stride2 = stride;
                }
                l.symbol = o + 4 + stride * count;
            }
        }
        10000 => {
            if block < 18 || b.len() - l.symbol < 6 {
                return None;
            }
            let o = l.symbol;
            let stride = u16_at(b, o);
            let count = u32::from_le_bytes(b[o + 2..o + 6].try_into().unwrap()) as usize;
            if stride < 25 || count > 8192 || stride * count > b.len() - o - 6 {
                return None;
            }
            l.group1 = o + 6;
            l.count1 = count;
            l.stride1 = stride;
            l.symbol = o + 6 + stride * count;
        }
        _ => return None,
    }
    if l.symbol >= b.len() || l.symbol + 1 + b[l.symbol] as usize != b.len() {
        None
    } else {
        Some(l)
    }
}

pub(super) fn decode(m: i64, e: i8) -> Result<Decimal> {
    let mut value = Decimal::from(m);
    for _ in 0..e.unsigned_abs() {
        value = if e > 0 {
            value.checked_mul(Decimal::TEN)
        } else {
            value.checked_div(Decimal::TEN)
        }
        .ok_or_else(|| anyhow::anyhow!("SBE decimal overflow"))?;
    }
    Ok(value)
}
