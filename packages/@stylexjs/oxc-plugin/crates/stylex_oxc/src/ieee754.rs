//! Math functions as V8 computes them (`src/base/ieee754.cc`, from FreeBSD's msun/fdlibm), where
//! Rust's `f64` methods (the platform libm) give a different last digit, or a different one on
//! another OS: `sin`, `cos`, `tan`, `cbrt`, `log`, `log2`, `log10`, `log1p`, `exp`, `expm1`,
//! `sinh`, `cosh`, `tanh`, `atan`, `atan2`, `asin`, `acos`, `atanh`, `asinh` and `acosh`. V8 runs
//! these same ports on every OS, so nothing here calls the host's libm (only `sqrt`, which
//! rounds correctly everywhere). Babel evaluates in Node, so these are the spec here.
//!
//! The host's Node (a GCC build with FMA contraction) still differs in rare last digits for
//! `asin`, `acos` and `cosh`, which a plain fdlibm port cannot follow; see FAILURES.md A29.
//! Owner: evaluator.

// Ported from fdlibm by way of FreeBSD msun and V8, which carry this notice:
//
// ====================================================
// Copyright (C) 1993-2004 by Sun Microsystems, Inc. All rights reserved.
//
// Developed at SunSoft, a Sun Microsystems, Inc. business.
// Permission to use, copy, modify, and distribute this
// software is freely granted, provided that this notice
// is preserved.
// ====================================================
//
// The constants keep fdlibm's printed digits.
#![allow(clippy::excessive_precision, clippy::approx_constant)]

fn high(x: f64) -> u32 {
  (x.to_bits() >> 32) as u32
}

fn low(x: f64) -> u32 {
  x.to_bits() as u32
}

fn from_words(hi: u32, lo: u32) -> f64 {
  f64::from_bits((u64::from(hi) << 32) | u64::from(lo))
}

fn with_high(x: f64, hi: u32) -> f64 {
  from_words(hi, low(x))
}

/// `Math.cbrt`.
pub fn cbrt(x: f64) -> f64 {
  const B1: u32 = 715_094_163;
  const B2: u32 = 696_219_795;
  const P0: f64 = 1.875_951_824_271_770_096_43;
  const P1: f64 = -1.884_979_795_433_771_698_75;
  const P2: f64 = 1.621_429_720_105_354_466_14;
  const P3: f64 = -0.758_397_934_778_766_047_437;
  const P4: f64 = 0.145_996_192_886_612_446_982;
  let mut hx = high(x);
  let lo = low(x);
  let sign = hx & 0x8000_0000;
  hx ^= sign;
  if hx >= 0x7ff0_0000 {
    return x + x;
  }
  let mut t;
  if hx < 0x0010_0000 {
    if (hx | lo) == 0 {
      return x;
    }
    t = from_words(0x4350_0000, 0) * x;
    let h = high(t);
    t = from_words(sign | ((h & 0x7fff_ffff) / 3 + B2), 0);
  } else {
    t = from_words(sign | (hx / 3 + B1), 0);
  }
  let r = (t * t) * (t / x);
  t *= (P0 + r * (P1 + r * P2)) + ((r * r) * r) * (P3 + r * P4);
  t = f64::from_bits((t.to_bits() + 0x8000_0000) & 0xffff_ffff_c000_0000);
  let s = t * t;
  let mut r = x / s;
  let w = t + t;
  r = (r - t) / (w + r);
  t + t * r
}

/// `Math.atanh`.
pub fn atanh(x: f64) -> f64 {
  let hx = high(x) as i32;
  let lx = low(x);
  let ix = (hx & 0x7fff_ffff) as u32;
  if (ix | ((lx | lx.wrapping_neg()) >> 31)) > 0x3ff0_0000 {
    return f64::NAN;
  }
  if ix == 0x3ff0_0000 {
    return if hx < 0 {
      f64::NEG_INFINITY
    } else {
      f64::INFINITY
    };
  }
  if ix < 0x3e30_0000 {
    return x;
  }
  let a = with_high(x, ix);
  let t = if ix < 0x3fe0_0000 {
    let t = a + a;
    0.5 * log1p(t + t * a / (1.0 - a))
  } else {
    0.5 * log1p((a + a) / (1.0 - a))
  };
  if hx >= 0 { t } else { -t }
}

/// `Math.asinh`.
pub fn asinh(x: f64) -> f64 {
  const LN2: f64 = 6.931_471_805_599_452_862_27e-01;
  let hx = high(x) as i32;
  let ix = (hx & 0x7fff_ffff) as u32;
  if ix >= 0x7ff0_0000 {
    return x + x;
  }
  if ix < 0x3e30_0000 {
    return x;
  }
  let w = if ix > 0x41b0_0000 {
    log(x.abs()) + LN2
  } else if ix > 0x4000_0000 {
    let t = x.abs();
    log(2.0 * t + 1.0 / ((x * x + 1.0).sqrt() + t))
  } else {
    let t = x * x;
    log1p(x.abs() + t / (1.0 + (1.0 + t).sqrt()))
  };
  if hx > 0 { w } else { -w }
}

/// `Math.acosh`.
pub fn acosh(x: f64) -> f64 {
  const LN2: f64 = 6.931_471_805_599_452_862_27e-01;
  let hx = high(x) as i32;
  let lx = low(x);
  if hx < 0x3ff0_0000 {
    f64::NAN
  } else if hx >= 0x41b0_0000 {
    if hx >= 0x7ff0_0000 {
      x + x
    } else {
      log(x) + LN2
    }
  } else if ((hx - 0x3ff0_0000) as u32 | lx) == 0 {
    0.0
  } else if hx > 0x4000_0000 {
    let t = x * x;
    log(2.0 * x - 1.0 / (x + (t - 1.0).sqrt()))
  } else {
    let t = x - 1.0;
    log1p(t + (2.0 * t + t * t).sqrt())
  }
}

/// `Math.log`.
pub fn log(x: f64) -> f64 {
  const LN2_HI: f64 = 6.931_471_803_691_238_164_90e-01;
  const LN2_LO: f64 = 1.908_214_929_270_587_700_02e-10;
  const TWO54: f64 = 1.801_439_850_948_198_400_00e+16;
  const LG1: f64 = 6.666_666_666_666_735_130e-01;
  const LG2: f64 = 3.999_999_999_940_941_908e-01;
  const LG3: f64 = 2.857_142_874_366_239_149e-01;
  const LG4: f64 = 2.222_219_843_214_978_396e-01;
  const LG5: f64 = 1.818_357_216_161_805_012e-01;
  const LG6: f64 = 1.531_383_769_920_937_332e-01;
  const LG7: f64 = 1.479_819_860_511_658_591e-01;
  let mut x = x;
  let mut hx = high(x) as i32;
  let lx = low(x);
  let mut k: i32 = 0;
  if hx < 0x0010_0000 {
    if ((hx & 0x7fff_ffff) as u32 | lx) == 0 {
      return f64::NEG_INFINITY;
    }
    if hx < 0 {
      return f64::NAN;
    }
    k -= 54;
    x *= TWO54;
    hx = high(x) as i32;
  }
  if hx >= 0x7ff0_0000 {
    return x + x;
  }
  k += (hx >> 20) - 1023;
  hx &= 0x000f_ffff;
  let i = (hx + 0x95f64) & 0x10_0000;
  x = with_high(x, (hx | (i ^ 0x3ff0_0000)) as u32);
  k += i >> 20;
  let f = x - 1.0;
  let dk = f64::from(k);
  if (0x000f_ffff & (2 + hx)) < 3 {
    if f == 0.0 {
      return if k == 0 {
        0.0
      } else {
        dk * LN2_HI + dk * LN2_LO
      };
    }
    let r = f * f * (0.5 - 0.333_333_333_333_333_33 * f);
    return if k == 0 {
      f - r
    } else {
      dk * LN2_HI - ((r - dk * LN2_LO) - f)
    };
  }
  let s = f / (2.0 + f);
  let z = s * s;
  let mut i = hx - 0x6147a;
  let w = z * z;
  let j = 0x6b851 - hx;
  let t1 = w * (LG2 + w * (LG4 + w * LG6));
  let t2 = z * (LG1 + w * (LG3 + w * (LG5 + w * LG7)));
  i |= j;
  let r = t2 + t1;
  if i > 0 {
    let hfsq = 0.5 * f * f;
    if k == 0 {
      f - (hfsq - s * (hfsq + r))
    } else {
      dk * LN2_HI - ((hfsq - (s * (hfsq + r) + dk * LN2_LO)) - f)
    }
  } else if k == 0 {
    f - s * (f - r)
  } else {
    dk * LN2_HI - ((s * (f - r) - dk * LN2_LO) - f)
  }
}

/// `Math.exp`.
pub fn exp(x: f64) -> f64 {
  const HALF: [f64; 2] = [0.5, -0.5];
  const O_THRESHOLD: f64 = 7.097_827_128_933_839_730_96e+02;
  const U_THRESHOLD: f64 = -7.451_332_191_019_411_084_20e+02;
  const LN2_HI: [f64; 2] = [
    6.931_471_803_691_238_164_90e-01,
    -6.931_471_803_691_238_164_90e-01,
  ];
  const LN2_LO: [f64; 2] = [
    1.908_214_929_270_587_700_02e-10,
    -1.908_214_929_270_587_700_02e-10,
  ];
  const INVLN2: f64 = 1.442_695_040_888_963_387_00e+00;
  const P1: f64 = 1.666_666_666_666_660_190_37e-01;
  const P2: f64 = -2.777_777_777_701_559_338_42e-03;
  const P3: f64 = 6.613_756_321_437_934_361_17e-05;
  const P4: f64 = -1.653_390_220_546_525_153_90e-06;
  const P5: f64 = 4.138_136_797_057_238_460_39e-08;
  const E: f64 = std::f64::consts::E;
  const TWOM1000: f64 = 9.332_636_185_032_188_789_90e-302;
  let mut x = x;
  let mut hx = high(x);
  let xsb = ((hx >> 31) & 1) as usize;
  hx &= 0x7fff_ffff;
  let (mut hi, mut lo, mut k) = (0.0, 0.0, 0i32);
  if hx >= 0x4086_2E42 {
    if hx >= 0x7ff0_0000 {
      if ((hx & 0xfffff) | low(x)) != 0 {
        return x + x;
      }
      return if xsb == 0 { x } else { 0.0 };
    }
    if x > O_THRESHOLD {
      return f64::INFINITY;
    }
    if x < U_THRESHOLD {
      return 0.0;
    }
  }
  if hx > 0x3fd6_2e42 {
    if hx < 0x3FF0_A2B2 {
      if x == 1.0 {
        return E;
      }
      hi = x - LN2_HI[xsb];
      lo = LN2_LO[xsb];
      k = 1 - xsb as i32 - xsb as i32;
    } else {
      k = (INVLN2 * x + HALF[xsb]) as i32;
      let t = f64::from(k);
      hi = x - t * LN2_HI[0];
      lo = t * LN2_LO[0];
    }
    x = hi - lo;
  } else if hx < 0x3e30_0000 {
    return 1.0 + x;
  }
  let t = x * x;
  let twopk = if k >= -1021 {
    from_words((0x3ff0_0000 + (k << 20)) as u32, 0)
  } else {
    from_words((0x3ff0_0000 + ((k + 1000) << 20)) as u32, 0)
  };
  let c = x - t * (P1 + t * (P2 + t * (P3 + t * (P4 + t * P5))));
  if k == 0 {
    return 1.0 - ((x * c) / (c - 2.0) - x);
  }
  let y = 1.0 - ((lo - (x * c) / (2.0 - c)) - hi);
  if k >= -1021 {
    if k == 1024 {
      return y * 2.0 * f64::from_bits(0x7fe0_0000_0000_0000);
    }
    y * twopk
  } else {
    y * twopk * TWOM1000
  }
}

/// `Math.atan`.
pub fn atan(x: f64) -> f64 {
  const ATANHI: [f64; 4] = [
    4.636_476_090_008_060_935_15e-01,
    7.853_981_633_974_482_789_99e-01,
    9.827_937_232_473_290_540_82e-01,
    1.570_796_326_794_896_558_00e+00,
  ];
  const ATANLO: [f64; 4] = [
    2.269_877_745_296_168_709_24e-17,
    3.061_616_997_868_383_017_93e-17,
    1.390_331_103_123_099_845_16e-17,
    6.123_233_995_736_766_035_87e-17,
  ];
  const AT: [f64; 11] = [
    3.333_333_333_333_293_180_27e-01,
    -1.999_999_999_987_648_324_76e-01,
    1.428_571_427_250_346_637_11e-01,
    -1.111_111_040_546_235_578_80e-01,
    9.090_887_133_436_506_561_96e-02,
    -7.691_876_205_044_829_994_95e-02,
    6.661_073_137_387_531_206_69e-02,
    -5.833_570_133_790_573_486_45e-02,
    4.976_877_994_615_932_360_17e-02,
    -3.653_157_274_421_691_552_70e-02,
    1.628_582_011_536_578_236_23e-02,
  ];
  let hx = high(x) as i32;
  let ix = (hx & 0x7fff_ffff) as u32;
  let mut x = x;
  let id: i32;
  if ix >= 0x4410_0000 {
    if ix > 0x7ff0_0000 || (ix == 0x7ff0_0000 && low(x) != 0) {
      return x + x;
    }
    return if hx > 0 {
      ATANHI[3] + ATANLO[3]
    } else {
      -ATANHI[3] - ATANLO[3]
    };
  }
  if ix < 0x3fdc_0000 {
    if ix < 0x3e40_0000 {
      return x;
    }
    id = -1;
  } else {
    x = x.abs();
    if ix < 0x3ff3_0000 {
      if ix < 0x3fe6_0000 {
        id = 0;
        x = (2.0 * x - 1.0) / (2.0 + x);
      } else {
        id = 1;
        x = (x - 1.0) / (x + 1.0);
      }
    } else if ix < 0x4003_8000 {
      id = 2;
      x = (x - 1.5) / (1.0 + 1.5 * x);
    } else {
      id = 3;
      x = -1.0 / x;
    }
  }
  let z = x * x;
  let w = z * z;
  let s1 = z * (AT[0] + w * (AT[2] + w * (AT[4] + w * (AT[6] + w * (AT[8] + w * AT[10])))));
  let s2 = w * (AT[1] + w * (AT[3] + w * (AT[5] + w * (AT[7] + w * AT[9]))));
  if id < 0 {
    return x - x * (s1 + s2);
  }
  let id = id as usize;
  let z = ATANHI[id] - ((x * (s1 + s2) - ATANLO[id]) - x);
  if hx < 0 { -z } else { z }
}

/// `Math.atan2`.
pub fn atan2(y: f64, x: f64) -> f64 {
  const PI_O_4: f64 = 7.853_981_633_974_482_790_0e-01;
  const PI_O_2: f64 = 1.570_796_326_794_896_558_0e+00;
  const PI: f64 = 3.141_592_653_589_793_116_0e+00;
  const PI_LO: f64 = 1.224_646_799_147_353_177_2e-16;
  let hx = high(x) as i32;
  let lx = low(x);
  let ix = (hx & 0x7fff_ffff) as u32;
  let hy = high(y) as i32;
  let ly = low(y);
  let iy = (hy & 0x7fff_ffff) as u32;
  if (ix | ((lx | lx.wrapping_neg()) >> 31)) > 0x7ff0_0000
    || (iy | ((ly | ly.wrapping_neg()) >> 31)) > 0x7ff0_0000
  {
    return x + y;
  }
  if ((hx as u32).wrapping_sub(0x3ff0_0000) | lx) == 0 {
    return atan(y);
  }
  let mut m = ((hy >> 31) & 1) | ((hx >> 30) & 2);
  if (iy | ly) == 0 {
    return match m {
      0 | 1 => y,
      2 => PI,
      _ => -PI,
    };
  }
  if (ix | lx) == 0 {
    return if hy < 0 { -PI_O_2 } else { PI_O_2 };
  }
  if ix == 0x7ff0_0000 {
    return if iy == 0x7ff0_0000 {
      match m {
        0 => PI_O_4,
        1 => -PI_O_4,
        2 => 3.0 * PI_O_4,
        _ => -3.0 * PI_O_4,
      }
    } else {
      match m {
        0 => 0.0,
        1 => -0.0,
        2 => PI,
        _ => -PI,
      }
    };
  }
  if iy == 0x7ff0_0000 {
    return if hy < 0 { -PI_O_2 } else { PI_O_2 };
  }
  let k = (iy as i32 - ix as i32) >> 20;
  let z = if k > 60 {
    m &= 1;
    PI_O_2 + 0.5 * PI_LO
  } else if hx < 0 && k < -60 {
    0.0
  } else {
    atan((y / x).abs())
  };
  match m {
    0 => z,
    1 => -z,
    2 => PI - (z - PI_LO),
    _ => (z - PI_LO) - PI,
  }
}

const PIO2_HI: f64 = 1.570_796_326_794_896_558_00e+00;
const PIO2_LO: f64 = 6.123_233_995_736_766_035_87e-17;
const PS0: f64 = 1.666_666_666_666_666_574_15e-01;
const PS1: f64 = -3.255_658_186_224_009_154_05e-01;
const PS2: f64 = 2.012_125_321_348_629_258_81e-01;
const PS3: f64 = -4.005_553_450_067_941_140_27e-02;
const PS4: f64 = 7.915_349_942_898_145_321_76e-04;
const PS5: f64 = 3.479_331_075_960_211_675_70e-05;
const QS1: f64 = -2.403_394_911_734_414_218_78e+00;
const QS2: f64 = 2.020_945_760_233_505_694_71e+00;
const QS3: f64 = -6.882_839_716_054_532_930_30e-01;
const QS4: f64 = 7.703_815_055_590_193_527_91e-02;

fn asin_pq(z: f64) -> (f64, f64) {
  (
    z * (PS0 + z * (PS1 + z * (PS2 + z * (PS3 + z * (PS4 + z * PS5))))),
    1.0 + z * (QS1 + z * (QS2 + z * (QS3 + z * QS4))),
  )
}

/// `Math.acos`.
pub fn acos(x: f64) -> f64 {
  const PI: f64 = 3.141_592_653_589_793_116_00e+00;
  let hx = high(x) as i32;
  let ix = (hx & 0x7fff_ffff) as u32;
  if ix >= 0x3ff0_0000 {
    if ((ix - 0x3ff0_0000) | low(x)) == 0 {
      return if hx > 0 { 0.0 } else { PI + 2.0 * PIO2_LO };
    }
    return f64::NAN;
  }
  if ix < 0x3fe0_0000 {
    if ix <= 0x3c60_0000 {
      return PIO2_HI + PIO2_LO;
    }
    let z = x * x;
    let (p, q) = asin_pq(z);
    let r = p / q;
    PIO2_HI - (x - (PIO2_LO - x * r))
  } else if hx < 0 {
    let z = (1.0 + x) * 0.5;
    let (p, q) = asin_pq(z);
    let s = z.sqrt();
    let r = p / q;
    let w = r * s - PIO2_LO;
    PI - 2.0 * (s + w)
  } else {
    let z = (1.0 - x) * 0.5;
    let s = z.sqrt();
    let df = from_words(high(s), 0);
    let c = (z - df * df) / (s + df);
    let (p, q) = asin_pq(z);
    let r = p / q;
    let w = r * s + c;
    2.0 * (df + w)
  }
}

/// `Math.asin`.
pub fn asin(x: f64) -> f64 {
  const PIO4_HI: f64 = 7.853_981_633_974_482_789_99e-01;
  let hx = high(x) as i32;
  let ix = (hx & 0x7fff_ffff) as u32;
  if ix >= 0x3ff0_0000 {
    if ((ix - 0x3ff0_0000) | low(x)) == 0 {
      return x * PIO2_HI + x * PIO2_LO;
    }
    return f64::NAN;
  } else if ix < 0x3fe0_0000 {
    if ix < 0x3e40_0000 {
      return x;
    }
    let t = x * x;
    let (p, q) = asin_pq(t);
    return x + x * (p / q);
  }
  let w = 1.0 - x.abs();
  let t = w * 0.5;
  let (p, q) = asin_pq(t);
  let s = t.sqrt();
  let t = if ix >= 0x3FEF_3333 {
    let w = p / q;
    PIO2_HI - (2.0 * (s + s * w) - PIO2_LO)
  } else {
    let w = from_words(high(s), 0);
    let c = (t - w * w) / (s + w);
    let r = p / q;
    let p = 2.0 * s * r - (PIO2_LO - 2.0 * c);
    let q = PIO4_HI - 2.0 * w;
    PIO4_HI - (p - q)
  };
  if hx > 0 { t } else { -t }
}

/// `Math.cosh`.
pub fn cosh(x: f64) -> f64 {
  const KCOSH_OVERFLOW: f64 = 710.475_860_073_943_9;
  let ix = high(x) & 0x7fff_ffff;
  if ix < 0x3fd6_2e43 {
    let t = expm1(x.abs());
    let w = 1.0 + t;
    if ix < 0x3c80_0000 {
      return w;
    }
    return 1.0 + (t * t) / (w + w);
  }
  if ix < 0x4036_0000 {
    let t = exp(x.abs());
    return 0.5 * t + 0.5 / t;
  }
  if ix < 0x4086_2e42 {
    return 0.5 * exp(x.abs());
  }
  if x.abs() <= KCOSH_OVERFLOW {
    let w = exp(0.5 * x.abs());
    let t = 0.5 * w;
    return t * w;
  }
  if ix >= 0x7ff0_0000 {
    return x * x;
  }
  f64::INFINITY
}

/// `Math.log10`.
pub fn log10(x: f64) -> f64 {
  const TWO54: f64 = 1.801_439_850_948_198_400_00e+16;
  const IVLN10: f64 = 4.342_944_819_032_518_166_68e-01;
  const LOG10_2HI: f64 = 3.010_299_956_636_117_713_06e-01;
  const LOG10_2LO: f64 = 3.694_239_077_158_930_786_16e-13;
  let mut x = x;
  let mut hx = high(x) as i32;
  let mut lx = low(x);
  let mut k: i32 = 0;
  if hx < 0x0010_0000 {
    if ((hx & 0x7fff_ffff) as u32 | lx) == 0 {
      return f64::NEG_INFINITY;
    }
    if hx < 0 {
      return f64::NAN;
    }
    k -= 54;
    x *= TWO54;
    hx = high(x) as i32;
    lx = low(x);
  }
  if hx >= 0x7ff0_0000 {
    return x + x;
  }
  if hx == 0x3ff0_0000 && lx == 0 {
    return 0.0;
  }
  k += (hx >> 20) - 1023;
  let i = ((k as u32) & 0x8000_0000) >> 31;
  let hx = (hx & 0x000f_ffff) as u32 | ((0x3ff - i) << 20);
  let y = f64::from(k + i as i32);
  let x = from_words(hx, lx);
  let z = y * LOG10_2LO + IVLN10 * log(x);
  z + y * LOG10_2HI
}

/// `Math.log1p`.
pub fn log1p(x: f64) -> f64 {
  const LN2_HI: f64 = 6.931_471_803_691_238_164_90e-01;
  const LN2_LO: f64 = 1.908_214_929_270_587_700_02e-10;
  const TWO54: f64 = 1.801_439_850_948_198_400_00e+16;
  const LP: [f64; 7] = [
    6.666_666_666_666_735_130e-01,
    3.999_999_999_940_941_908e-01,
    2.857_142_874_366_239_149e-01,
    2.222_219_843_214_978_396e-01,
    1.818_357_216_161_805_012e-01,
    1.531_383_769_920_937_332e-01,
    1.479_819_860_511_658_591e-01,
  ];
  let hx = high(x) as i32;
  let ax = hx & 0x7fff_ffff;
  let mut k = 1i32;
  let mut f = 0.0;
  let mut hu = 0i32;
  let mut c = 0.0;
  if hx < 0x3FDA_827A {
    if ax >= 0x3ff0_0000 {
      return if x == -1.0 {
        f64::NEG_INFINITY
      } else {
        f64::NAN
      };
    }
    if ax < 0x3e20_0000 {
      if TWO54 + x > 0.0 && ax < 0x3c90_0000 {
        return x;
      }
      return x - x * x * 0.5;
    }
    if hx > 0 || hx <= 0xbfd2_bec4_u32 as i32 {
      k = 0;
      f = x;
      hu = 1;
    }
  }
  if hx >= 0x7ff0_0000 {
    return x + x;
  }
  if k != 0 {
    let mut u;
    if hx < 0x4340_0000 {
      u = 1.0 + x;
      hu = high(u) as i32;
      k = (hu >> 20) - 1023;
      c = if k > 0 { 1.0 - (u - x) } else { x - (u - 1.0) };
      c /= u;
    } else {
      u = x;
      hu = high(u) as i32;
      k = (hu >> 20) - 1023;
      c = 0.0;
    }
    hu &= 0x000f_ffff;
    if hu < 0x6a09e {
      u = with_high(u, (hu | 0x3ff0_0000) as u32);
    } else {
      k += 1;
      u = with_high(u, (hu | 0x3fe0_0000) as u32);
      hu = (0x0010_0000 - hu) >> 2;
    }
    f = u - 1.0;
  }
  let hfsq = 0.5 * f * f;
  let dk = f64::from(k);
  if hu == 0 {
    if f == 0.0 {
      if k == 0 {
        return 0.0;
      }
      c += dk * LN2_LO;
      return dk * LN2_HI + c;
    }
    let r = hfsq * (1.0 - 0.666_666_666_666_666_66 * f);
    return if k == 0 {
      f - r
    } else {
      dk * LN2_HI - ((r - (dk * LN2_LO + c)) - f)
    };
  }
  let s = f / (2.0 + f);
  let z = s * s;
  let r =
    z * (LP[0] + z * (LP[1] + z * (LP[2] + z * (LP[3] + z * (LP[4] + z * (LP[5] + z * LP[6]))))));
  if k == 0 {
    f - (hfsq - s * (hfsq + r))
  } else {
    dk * LN2_HI - ((hfsq - (s * (hfsq + r) + (dk * LN2_LO + c))) - f)
  }
}

/// `Math.sinh`.
pub fn sinh(x: f64) -> f64 {
  const KSINH_OVERFLOW: f64 = 710.475_860_073_943_9;
  const TWO_M28: f64 = 3.725_290_298_461_914e-9;
  const LOG_MAXD: f64 = 709.782_226_562_5;
  let h = if x < 0.0 { -0.5 } else { 0.5 };
  let ax = x.abs();
  if ax < 22.0 {
    if ax < TWO_M28 {
      return x;
    }
    let t = expm1(ax);
    if ax < 1.0 {
      return h * (2.0 * t - t * t / (t + 1.0));
    }
    return h * (t + t / (t + 1.0));
  }
  if ax < LOG_MAXD {
    return h * exp(ax);
  }
  if ax <= KSINH_OVERFLOW {
    let w = exp(0.5 * ax);
    let t = h * w;
    return t * w;
  }
  x * 1.0e307
}

/// `Math.tanh`.
pub fn tanh(x: f64) -> f64 {
  let jx = high(x) as i32;
  let ix = jx & 0x7fff_ffff;
  if ix >= 0x7ff0_0000 {
    return if jx >= 0 {
      1.0 / x + 1.0
    } else {
      1.0 / x - 1.0
    };
  }
  let z = if ix < 0x4036_0000 {
    if ix < 0x3e30_0000 {
      return x;
    }
    if ix >= 0x3ff0_0000 {
      let t = expm1(2.0 * x.abs());
      1.0 - 2.0 / (t + 2.0)
    } else {
      let t = expm1(-2.0 * x.abs());
      -t / (t + 2.0)
    }
  } else {
    1.0
  };
  if jx >= 0 { z } else { -z }
}

fn kernel_sin(x: f64, y: f64, iy: bool) -> f64 {
  const S1: f64 = -1.666_666_666_666_663_243_48e-01;
  const S2: f64 = 8.333_333_333_322_489_461_24e-03;
  const S3: f64 = -1.984_126_982_985_794_931_34e-04;
  const S4: f64 = 2.755_731_370_707_006_767_89e-06;
  const S5: f64 = -2.505_076_025_340_686_341_95e-08;
  const S6: f64 = 1.589_690_995_211_550_102_21e-10;
  let ix = high(x) & 0x7fff_ffff;
  if ix < 0x3e40_0000 && x as i32 == 0 {
    return x;
  }
  let z = x * x;
  let v = z * x;
  let r = S2 + z * (S3 + z * (S4 + z * (S5 + z * S6)));
  if !iy {
    x + v * (S1 + z * r)
  } else {
    x - ((z * (0.5 * y - v * r) - y) - v * S1)
  }
}

fn kernel_cos(x: f64, y: f64) -> f64 {
  const C1: f64 = 4.166_666_666_666_660_190_37e-02;
  const C2: f64 = -1.388_888_888_887_410_957_49e-03;
  const C3: f64 = 2.480_158_728_947_672_941_78e-05;
  const C4: f64 = -2.755_731_435_139_066_330_35e-07;
  const C5: f64 = 2.087_572_321_298_174_827_90e-09;
  const C6: f64 = -1.135_964_755_778_819_482_65e-11;
  let ix = high(x) & 0x7fff_ffff;
  if ix < 0x3e40_0000 && x as i32 == 0 {
    return 1.0;
  }
  let z = x * x;
  let r = z * (C1 + z * (C2 + z * (C3 + z * (C4 + z * (C5 + z * C6)))));
  if ix < 0x3FD3_3333 {
    return 1.0 - (0.5 * z - (z * r - x * y));
  }
  let qx = if ix > 0x3fe9_0000 {
    0.28125
  } else {
    from_words(ix - 0x0020_0000, 0)
  };
  let hz = 0.5 * z - qx;
  let a = 1.0 - qx;
  a - (hz - (z * r - x * y))
}

/// fdlibm's `__ieee754_rem_pio2`. `None` for infinities and NaN.
fn rem_pio2(x: f64) -> Option<(i32, f64, f64)> {
  const INVPIO2: f64 = 6.366_197_723_675_813_824_33e-01;
  const PIO2_1: f64 = 1.570_796_326_734_125_614_17e+00;
  const PIO2_1T: f64 = 6.077_100_506_506_192_249_32e-11;
  const PIO2_2: f64 = 6.077_100_506_303_965_976_60e-11;
  const PIO2_2T: f64 = 2.022_266_248_795_950_631_54e-21;
  const PIO2_3: f64 = 2.022_266_248_711_166_455_80e-21;
  const PIO2_3T: f64 = 8.478_427_660_368_899_569_97e-32;
  let hx = high(x) as i32;
  let ix = (hx & 0x7fff_ffff) as u32;
  if ix <= 0x3fe9_21fb {
    return Some((0, x, 0.0));
  }
  if ix < 0x4002_d97c {
    return Some(if hx > 0 {
      let mut z = x - PIO2_1;
      if ix != 0x3ff9_21fb {
        let y0 = z - PIO2_1T;
        (1, y0, (z - y0) - PIO2_1T)
      } else {
        z -= PIO2_2;
        let y0 = z - PIO2_2T;
        (1, y0, (z - y0) - PIO2_2T)
      }
    } else {
      let mut z = x + PIO2_1;
      if ix != 0x3ff9_21fb {
        let y0 = z + PIO2_1T;
        (-1, y0, (z - y0) + PIO2_1T)
      } else {
        z += PIO2_2;
        let y0 = z + PIO2_2T;
        (-1, y0, (z - y0) + PIO2_2T)
      }
    });
  }
  if ix > 0x4139_21fb {
    return rem_pio2_large(x);
  }
  let t = x.abs();
  let n = (t * INVPIO2 + 0.5) as i32;
  let fn_ = f64::from(n);
  let mut r = t - fn_ * PIO2_1;
  let mut w = fn_ * PIO2_1T;
  let j = (ix >> 20) as i32;
  let mut y0 = r - w;
  let mut i = j - ((high(y0) >> 20) & 0x7ff) as i32;
  if i > 16 {
    let t = r;
    w = fn_ * PIO2_2;
    r = t - w;
    w = fn_ * PIO2_2T - ((t - r) - w);
    y0 = r - w;
    i = j - ((high(y0) >> 20) & 0x7ff) as i32;
    if i > 49 {
      let t = r;
      w = fn_ * PIO2_3;
      r = t - w;
      w = fn_ * PIO2_3T - ((t - r) - w);
      y0 = r - w;
    }
  }
  let y1 = (r - y0) - w;
  Some(if hx < 0 { (-n, -y0, -y1) } else { (n, y0, y1) })
}

/// `Math.sin`.
pub fn sin(x: f64) -> f64 {
  if high(x) & 0x7fff_ffff >= 0x7ff0_0000 {
    return f64::NAN;
  }
  match rem_pio2(x) {
    Some((n, a, b)) => match n & 3 {
      // |x| <= pi/4 needs no reduction (fdlibm's `__kernel_sin(x, 0, 0)`). A reduced x can
      // have n = 0 too: large arguments give n mod 8.
      0 => kernel_sin(a, b, high(x) & 0x7fff_ffff > 0x3fe9_21fb),
      1 => kernel_cos(a, b),
      2 => -kernel_sin(a, b, true),
      _ => -kernel_cos(a, b),
    },
    None => f64::NAN,
  }
}

/// `Math.cos`.
pub fn cos(x: f64) -> f64 {
  if high(x) & 0x7fff_ffff >= 0x7ff0_0000 {
    return f64::NAN;
  }
  match rem_pio2(x) {
    Some((n, a, b)) => match n & 3 {
      0 => kernel_cos(a, b),
      1 => -kernel_sin(a, b, true),
      2 => -kernel_cos(a, b),
      _ => kernel_sin(a, b, true),
    },
    None => f64::NAN,
  }
}

/// `x * 2^n`, rounded once (`scalbn`).
fn scalbn(x: f64, mut n: i32) -> f64 {
  let mut y = x;
  if n > 1023 {
    y *= from_words(0x7fe0_0000, 0);
    n -= 1023;
    if n > 1023 {
      y *= from_words(0x7fe0_0000, 0);
      n -= 1023;
      n = n.min(1023);
    }
  } else if n < -1022 {
    // 2^-1022 * 2^53, so the second scaling rounds once.
    y *= from_words(0x0010_0000, 0) * from_words(0x4340_0000, 0);
    n += 1022 - 53;
    if n < -1022 {
      y *= from_words(0x0010_0000, 0) * from_words(0x4340_0000, 0);
      n += 1022 - 53;
      n = n.max(-1022);
    }
  }
  y * from_words(((0x3ff + n) as u32) << 20, 0)
}

/// fdlibm's `__ieee754_rem_pio2` past 2^19 * pi/2: splits |x| into 24-bit pieces for
/// `kernel_rem_pio2`. `None` for infinities and NaN.
fn rem_pio2_large(x: f64) -> Option<(i32, f64, f64)> {
  const TWO24: f64 = 1.677_721_600_000_000_000_00e+07;
  let hx = high(x) as i32;
  let ix = hx & 0x7fff_ffff;
  if ix >= 0x7ff0_0000 {
    return None;
  }
  // z = scalbn(|x|, ilogb(x) - 23)
  let e0 = (ix >> 20) - 1046;
  let mut z = from_words((ix - ((e0 as u32) << 20) as i32) as u32, low(x));
  let mut tx = [0.0; 3];
  for t in tx.iter_mut().take(2) {
    *t = f64::from(z as i32);
    z = (z - *t) * TWO24;
  }
  tx[2] = z;
  let mut nx = 3;
  while tx[nx - 1] == 0.0 {
    nx -= 1;
  }
  let (n, y0, y1) = kernel_rem_pio2(&tx[..nx], e0);
  Some(if hx < 0 { (-n, -y0, -y1) } else { (n, y0, y1) })
}

/// 396 hex digits of 2/pi, 24 bits a word.
const TWO_OVER_PI: [i32; 66] = [
  0xA2F983, 0x6E4E44, 0x1529FC, 0x2757D1, 0xF534DD, 0xC0DB62, 0x95993C, 0x439041, 0xFE5163,
  0xABDEBB, 0xC561B7, 0x246E3A, 0x424DD2, 0xE00649, 0x2EEA09, 0xD1921C, 0xFE1DEB, 0x1CB129,
  0xA73EE8, 0x8235F5, 0x2EBB44, 0x84E99C, 0x7026B4, 0x5F7E41, 0x3991D6, 0x398353, 0x39F49C,
  0x845F8B, 0xBDF928, 0x3B1FF8, 0x97FFDE, 0x05980F, 0xEF2F11, 0x8B5A0A, 0x6D1F6D, 0x367ECF,
  0x27CB09, 0xB74F46, 0x3F669E, 0x5FEA2D, 0x7527BA, 0xC7EBE5, 0xF17B3D, 0x0739F7, 0x8A5292,
  0xEA6BFB, 0x5FB11F, 0x8D5D08, 0x560330, 0x46FC7B, 0x6BABF0, 0xCFBC20, 0x9AF436, 0x1DA9E3,
  0x91615E, 0xE61B08, 0x659985, 0x5F14A0, 0x68408D, 0xFFD880, 0x4D7327, 0x310606, 0x1556CA,
  0x73A8C9, 0x60E27B, 0xC08C6B,
];

/// fdlibm's `__kernel_rem_pio2` with `prec` 2 (53-bit results in two doubles): `x` (24-bit
/// pieces, scaled by 2^-e0) rem pi/2. Returns the last three bits of the quotient and the
/// remainder.
fn kernel_rem_pio2(x: &[f64], e0: i32) -> (i32, f64, f64) {
  const PIO2: [f64; 8] = [
    1.570_796_251_296_997_070_31e+00,
    7.549_789_415_861_596_353_35e-08,
    5.390_302_529_957_764_765_54e-15,
    3.282_003_415_807_912_941_23e-22,
    1.270_655_753_080_676_073_49e-29,
    1.229_333_089_811_113_289_32e-36,
    2.733_700_538_164_645_596_24e-44,
    2.167_416_838_778_048_194_44e-51,
  ];
  const TWO24: f64 = 1.677_721_600_000_000_000_00e+07;
  const TWO_M24: f64 = 5.960_464_477_539_062_500_00e-08;
  let ipio2 = &TWO_OVER_PI;
  let jk: i32 = 4; // init_jk[2]
  let jp = jk;
  let jx = x.len() as i32 - 1;
  let jv = ((e0 - 3) / 24).max(0);
  let mut q0 = e0 - 24 * (jv + 1);
  let mut f = [0.0f64; 20];
  let mut q = [0.0f64; 20];
  let mut fq = [0.0f64; 20];
  let mut iq = [0i32; 20];
  for (j, fi) in (jv - jx..).zip(f.iter_mut().take((jx + jk + 1) as usize)) {
    *fi = if j < 0 {
      0.0
    } else {
      f64::from(ipio2[j as usize])
    };
  }
  for i in 0..=jk {
    let mut fw = 0.0;
    for j in 0..=jx {
      fw += x[j as usize] * f[(jx + i - j) as usize];
    }
    q[i as usize] = fw;
  }
  let mut jz = jk;
  let (mut n, mut z, ih) = loop {
    // Distill q[] into iq[] in reverse.
    let mut z = q[jz as usize];
    let mut i = 0usize;
    let mut j = jz;
    while j > 0 {
      let fw = f64::from((TWO_M24 * z) as i32);
      iq[i] = (z - TWO24 * fw) as i32;
      z = q[(j - 1) as usize] + fw;
      i += 1;
      j -= 1;
    }
    z = scalbn(z, q0);
    z -= 8.0 * (z * 0.125).floor();
    let mut n = z as i32;
    z -= f64::from(n);
    let mut ih = 0;
    let top = (jz - 1) as usize;
    if q0 > 0 {
      let i = iq[top] >> (24 - q0);
      n += i;
      iq[top] -= i << (24 - q0);
      ih = iq[top] >> (23 - q0);
    } else if q0 == 0 {
      ih = iq[top] >> 23;
    } else if z >= 0.5 {
      ih = 2;
    }
    if ih > 0 {
      n += 1;
      let mut carry = 0;
      for v in iq.iter_mut().take(jz as usize) {
        let j = *v;
        if carry == 0 {
          if j != 0 {
            carry = 1;
            *v = 0x0100_0000 - j;
          }
        } else {
          *v = 0x00ff_ffff - j;
        }
      }
      match q0 {
        1 => iq[top] &= 0x007f_ffff,
        2 => iq[top] &= 0x003f_ffff,
        _ => {},
      }
      if ih == 2 {
        z = 1.0 - z;
        if carry != 0 {
          z -= scalbn(1.0, q0);
        }
      }
    }
    if z == 0.0 {
      let mut j = 0;
      let mut i = jz - 1;
      while i >= jk {
        j |= iq[i as usize];
        i -= 1;
      }
      if j == 0 {
        // Recompute with more terms.
        let mut k = 1;
        while jk >= k && iq[(jk - k) as usize] == 0 {
          k += 1;
        }
        for i in jz + 1..=jz + k {
          f[(jx + i) as usize] = f64::from(ipio2[(jv + i) as usize]);
          let mut fw = 0.0;
          for j in 0..=jx {
            fw += x[j as usize] * f[(jx + i - j) as usize];
          }
          q[i as usize] = fw;
        }
        jz += k;
        continue;
      }
    }
    break (n, z, ih);
  };
  // Chop off zero terms.
  if z == 0.0 {
    jz -= 1;
    q0 -= 24;
    while iq[jz as usize] == 0 {
      jz -= 1;
      q0 -= 24;
    }
  } else {
    z = scalbn(z, -q0);
    if z >= TWO24 {
      let fw = f64::from((TWO_M24 * z) as i32);
      iq[jz as usize] = (z - TWO24 * fw) as i32;
      jz += 1;
      q0 += 24;
      iq[jz as usize] = fw as i32;
    } else {
      iq[jz as usize] = z as i32;
    }
  }
  let mut fw = scalbn(1.0, q0);
  let mut i = jz;
  while i >= 0 {
    q[i as usize] = fw * f64::from(iq[i as usize]);
    fw *= TWO_M24;
    i -= 1;
  }
  let mut i = jz;
  while i >= 0 {
    let mut fw = 0.0;
    let mut k = 0;
    while k <= jp && k <= jz - i {
      fw += PIO2[k as usize] * q[(i + k) as usize];
      k += 1;
    }
    fq[(jz - i) as usize] = fw;
    i -= 1;
  }
  let mut fw = 0.0;
  let mut i = jz;
  while i >= 0 {
    fw += fq[i as usize];
    i -= 1;
  }
  let y0 = if ih == 0 { fw } else { -fw };
  let mut fw = fq[0] - fw;
  for v in fq.iter().take(jz as usize + 1).skip(1) {
    fw += *v;
  }
  let y1 = if ih == 0 { fw } else { -fw };
  n &= 7;
  (n, y0, y1)
}

/// fdlibm's `__kernel_tan` on [-pi/4, pi/4]: tan(x + y) when `odd` is false, -1/tan(x + y)
/// when it is true.
fn kernel_tan(mut x: f64, mut y: f64, odd: bool) -> f64 {
  const T: [f64; 13] = [
    3.333_333_333_333_340_919_86e-01,
    1.333_333_333_332_012_426_99e-01,
    5.396_825_397_622_605_213_77e-02,
    2.186_948_829_485_954_245_99e-02,
    8.863_239_823_599_300_057_37e-03,
    3.592_079_107_591_312_353_56e-03,
    1.456_209_454_325_290_255_16e-03,
    5.880_412_408_202_640_968_74e-04,
    2.464_631_348_184_699_068_12e-04,
    7.817_944_429_395_570_923_00e-05,
    7.140_724_913_826_081_903_05e-05,
    -1.855_863_748_552_754_566_54e-05,
    2.590_730_518_636_337_128_84e-05,
  ];
  const PIO4: f64 = 7.853_981_633_974_482_789_99e-01;
  const PIO4LO: f64 = 3.061_616_997_868_383_017_93e-17;
  let iy: i32 = if odd { -1 } else { 1 };
  let hx = high(x) as i32;
  let ix = hx & 0x7fff_ffff;
  if ix < 0x3e30_0000 && x as i32 == 0 {
    if ((ix as u32 | low(x)) | (iy + 1) as u32) == 0 {
      return 1.0 / x.abs();
    }
    if iy == 1 {
      return x;
    }
    // -1 / (x + y), carefully.
    let w = x + y;
    let z = from_words(high(w), 0);
    let v = y - (z - x);
    let a = -1.0 / w;
    let t = from_words(high(a), 0);
    let s = 1.0 + t * z;
    return t + a * (s + t * v);
  }
  if ix >= 0x3FE5_9428 {
    if hx < 0 {
      x = -x;
      y = -y;
    }
    let z = PIO4 - x;
    let w = PIO4LO - y;
    x = z + w;
    y = 0.0;
  }
  let z = x * x;
  let w = z * z;
  let mut r = T[1] + w * (T[3] + w * (T[5] + w * (T[7] + w * (T[9] + w * T[11]))));
  let mut v = z * (T[2] + w * (T[4] + w * (T[6] + w * (T[8] + w * (T[10] + w * T[12])))));
  let s = z * x;
  r = y + z * (s * (r + v) + y);
  r += T[0] * s;
  let w = x + r;
  if ix >= 0x3FE5_9428 {
    v = f64::from(iy);
    return f64::from(1 - ((hx >> 30) & 2)) * (v - 2.0 * (x - (w * w / (w + v) - r)));
  }
  if iy == 1 {
    return w;
  }
  // -1 / (x + r), accurately.
  let z = from_words(high(w), 0);
  let v = r - (z - x);
  let a = -1.0 / w;
  let t = from_words(high(a), 0);
  let s = 1.0 + t * z;
  t + a * (s + t * v)
}

/// `Math.tan`.
pub fn tan(x: f64) -> f64 {
  let ix = high(x) & 0x7fff_ffff;
  if ix <= 0x3fe9_21fb {
    return kernel_tan(x, 0.0, false);
  }
  match rem_pio2(x) {
    Some((n, a, b)) => kernel_tan(a, b, n & 1 != 0),
    None => f64::NAN,
  }
}

/// `Math.expm1`.
pub fn expm1(mut x: f64) -> f64 {
  const O_THRESHOLD: f64 = 7.097_827_128_933_839_730_96e+02;
  const LN2_HI: f64 = 6.931_471_803_691_238_164_90e-01;
  const LN2_LO: f64 = 1.908_214_929_270_587_700_02e-10;
  const INVLN2: f64 = 1.442_695_040_888_963_387_00e+00;
  const Q1: f64 = -3.333_333_333_333_313_164_28e-02;
  const Q2: f64 = 1.587_301_587_254_814_601_65e-03;
  const Q3: f64 = -7.936_507_578_674_879_424_73e-05;
  const Q4: f64 = 4.008_217_827_329_362_395_52e-06;
  const Q5: f64 = -2.010_992_181_836_243_713_26e-07;
  let hx0 = high(x);
  let xsb = hx0 & 0x8000_0000;
  let hx = hx0 & 0x7fff_ffff;
  if hx >= 0x4043_687A {
    if hx >= 0x4086_2E42 {
      if hx >= 0x7ff0_0000 {
        if ((hx & 0xfffff) | low(x)) != 0 {
          return x + x;
        }
        return if xsb == 0 { x } else { -1.0 };
      }
      if x > O_THRESHOLD {
        return f64::INFINITY;
      }
    }
    if xsb != 0 {
      return -1.0;
    }
  }
  let k: i32;
  let mut c = 0.0;
  if hx > 0x3FD6_2E42 {
    let (hi, lo);
    if hx < 0x3FF0_A2B2 {
      if xsb == 0 {
        hi = x - LN2_HI;
        lo = LN2_LO;
        k = 1;
      } else {
        hi = x + LN2_HI;
        lo = -LN2_LO;
        k = -1;
      }
    } else {
      k = (INVLN2 * x + if xsb == 0 { 0.5 } else { -0.5 }) as i32;
      let t = f64::from(k);
      hi = x - t * LN2_HI;
      lo = t * LN2_LO;
    }
    x = hi - lo;
    c = (hi - x) - lo;
  } else if hx < 0x3C90_0000 {
    return x;
  } else {
    k = 0;
  }
  let hfx = 0.5 * x;
  let hxs = x * hfx;
  let r1 = 1.0 + hxs * (Q1 + hxs * (Q2 + hxs * (Q3 + hxs * (Q4 + hxs * Q5))));
  let t = 3.0 - r1 * hfx;
  let mut e = hxs * ((r1 - t) / (6.0 - x * t));
  if k == 0 {
    return x - (x * e - hxs);
  }
  let twopk = from_words((0x3ff0_0000 + ((k as u32) << 20) as i32) as u32, 0);
  e = x * (e - c) - c;
  e -= hxs;
  if k == -1 {
    return 0.5 * (x - e) - 0.5;
  }
  if k == 1 {
    return if x < -0.25 {
      -2.0 * (e - (x + 0.5))
    } else {
      1.0 + 2.0 * (x - e)
    };
  }
  if k <= -2 || k > 56 {
    let mut y = 1.0 - (e - x);
    if k == 1024 {
      y = y * 2.0 * 8.988_465_674_311_58e+307;
    } else {
      y *= twopk;
    }
    return y - 1.0;
  }
  if k < 20 {
    let t = from_words((0x3ff0_0000 - (0x0020_0000 >> k)) as u32, 0);
    let y = t - (e - x);
    y * twopk
  } else {
    let t = from_words(((0x3ff - k) << 20) as u32, 0);
    let y = x - (e + t);
    (y + 1.0) * twopk
  }
}

/// `Math.log2` (FreeBSD's `e_log2.c`, as V8 has it).
pub fn log2(mut x: f64) -> f64 {
  const TWO54: f64 = 1.801_439_850_948_198_400_00e+16;
  const IVLN2HI: f64 = 1.442_695_040_721_446_275_71e+00;
  const IVLN2LO: f64 = 1.675_171_316_488_651_183_53e-10;
  const LG: [f64; 7] = [
    6.666_666_666_666_735_130e-01,
    3.999_999_999_940_941_908e-01,
    2.857_142_874_366_239_149e-01,
    2.222_219_843_214_978_396e-01,
    1.818_357_216_161_805_012e-01,
    1.531_383_769_920_937_332e-01,
    1.479_819_860_511_658_591e-01,
  ];
  let mut hx = high(x) as i32;
  let lx = low(x);
  let mut k = 0i32;
  if hx < 0x0010_0000 {
    if ((hx & 0x7fff_ffff) as u32 | lx) == 0 {
      return f64::NEG_INFINITY;
    }
    if hx < 0 {
      return f64::NAN;
    }
    k -= 54;
    x *= TWO54;
    hx = high(x) as i32;
  }
  if hx >= 0x7ff0_0000 {
    return x + x;
  }
  if hx == 0x3ff0_0000 && lx == 0 {
    return 0.0;
  }
  k += (hx >> 20) - 1023;
  hx &= 0x000f_ffff;
  let i = (hx + 0x95f64) & 0x0010_0000;
  x = with_high(x, (hx | (i ^ 0x3ff0_0000)) as u32);
  k += i >> 20;
  let y = f64::from(k);
  let f = x - 1.0;
  let hfsq = 0.5 * f * f;
  // k_log1p(f)
  let s = f / (2.0 + f);
  let z = s * s;
  let w = z * z;
  let t1 = w * (LG[1] + w * (LG[3] + w * LG[5]));
  let t2 = z * (LG[0] + w * (LG[2] + w * (LG[4] + w * LG[6])));
  let r = s * (hfsq + (t2 + t1));
  let hi = from_words(high(f - hfsq), 0);
  let lo = (f - hi) - hfsq + r;
  let mut val_hi = hi * IVLN2HI;
  let mut val_lo = (lo + hi) * IVLN2LO + lo * IVLN2HI;
  let w = y + val_hi;
  val_lo += (y - w) + val_hi;
  val_hi = w;
  val_lo + val_hi
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn match_node() {
    assert_eq!(cbrt(-7.25), -1.935_438_320_313_898_5);
    assert_eq!(cbrt(255.0), 6.341_325_705_384_998);
    assert_eq!(cbrt(27.0), 3.0);
    assert_eq!(cbrt(-0.0).to_bits(), (-0.0f64).to_bits());
    assert!(atanh(2.0).is_nan());
    assert_eq!(atanh(-1.0), f64::NEG_INFINITY);
    assert_eq!(acosh(1.0), 0.0);
    assert_eq!(atanh(0.5), 0.549_306_144_334_054_8);
    assert_eq!(log(10.0), std::f64::consts::LN_10);
    assert_eq!(exp(1.0), std::f64::consts::E);
    assert_eq!(atan2(1.0, -1.0), 2.356_194_490_192_345);
    assert_eq!(log10(1000.0), 3.0);
    assert_eq!(sin(2.5), 0.598_472_144_103_956_4);
    assert_eq!(cos(0.1), 0.995_004_165_278_025_7);
    assert_eq!(
      tanh(-3.927_791_637_834_161_7e-10),
      -3.927_791_637_834_161_7e-10
    );
    // V8's own ports, not the host libm, so the same on every OS.
    assert_eq!(atanh(0.5).to_bits(), 0.549_306_144_334_054_8f64.to_bits());
    assert_eq!(expm1(1e-5), 1.000_005_000_016_666_8e-5);
    assert_eq!(log2(8.0), 3.0);
    assert_eq!(log2(3.0), 1.584_962_500_721_156);
    assert_eq!(tan(1.0), 1.557_407_724_654_902_3);
    assert_eq!(sin(1e300), -0.817_881_912_115_908_5);
    assert_eq!(cos(1e22), 0.523_214_785_395_139);
  }

  /// Each function on inputs across its range, against the Node running the tests.
  #[test]
  fn match_the_running_node() {
    let unary: [(&str, fn(f64) -> f64); 19] = [
      ("acos", acos),
      ("acosh", acosh),
      ("asin", asin),
      ("asinh", asinh),
      ("atan", atan),
      ("atanh", atanh),
      ("cbrt", cbrt),
      ("cos", cos),
      ("cosh", cosh),
      ("exp", exp),
      ("expm1", expm1),
      ("log", log),
      ("log10", log10),
      ("log1p", log1p),
      ("log2", log2),
      ("sin", sin),
      ("sinh", sinh),
      ("tan", tan),
      ("tanh", tanh),
    ];
    let mut next = crate::node_check::uniform(0x5eed_1e37);
    let mut inputs = vec![];
    for i in 0..6000 {
      let u = next();
      let x = match i % 6 {
        0 => u * 2.0 - 1.0,
        1 => (u - 0.5) * 20.0,
        2 => (u - 0.5) * 2000.0,
        3 => (u - 0.5) * 1e7,
        4 => (if u < 0.5 { -1.0 } else { 1.0 }) * 10f64.powf(next() * 600.0 - 300.0),
        _ => 1.0 + (u - 0.5) * 1e-6,
      };
      inputs.push(x);
    }
    let lines: Vec<String> = inputs.iter().map(|&x| crate::node_check::hex(x)).collect();
    let names: Vec<&str> = unary.iter().map(|(n, _)| *n).collect();
    let script = format!(
      "{}const fns = {:?}.map((n) => Math[n]);\n\
       for (const l of lines) {{ const x = unhex(l); console.log(fns.map((f) => hex(f(x))).join(' ') + ' ' + hex(Math.atan2(x, 0.75 - x))); }}",
      crate::node_check::JS_HEX,
      names
    );
    let Some(out) = crate::node_check::run(&script, &lines) else {
      return;
    };
    // A Node compiled with fused multiply-adds (its macOS arm64 build, or a GCC build with FMA)
    // rounds the last digit differently now and then. js/index.js sees that on
    // `builtins::MATH_PROBES` and folds Math calls with that Node instead of these ports.
    let probes: Vec<String> = crate::builtins::MATH_PROBES
      .iter()
      .map(|&(f, x, y)| {
        format!(
          "{f} {} {}",
          crate::node_check::hex(x),
          crate::node_check::hex(y)
        )
      })
      .collect();
    let probe_script = format!(
      "{}for (const l of lines) {{ const [f, x, y] = l.split(' '); console.log(hex(Math[f](unhex(x), unhex(y)))); }}",
      crate::node_check::JS_HEX
    );
    let via_host = crate::node_check::run(&probe_script, &probes).is_some_and(|r| {
      !crate::builtins::math_results_match(
        &r.iter()
          .map(|l| crate::node_check::unhex(l))
          .collect::<Vec<_>>(),
      )
    });
    let differs =
      |ours: f64, want: f64| ours.to_bits() != want.to_bits() && !(ours.is_nan() && want.is_nan());
    let mut bad: Vec<String> = vec![];
    for (x, line) in inputs.iter().zip(&out) {
      let got: Vec<f64> = line.split(' ').map(crate::node_check::unhex).collect();
      for ((name, f), want) in unary.iter().zip(&got) {
        let ours = f(*x);
        if differs(ours, *want) {
          bad.push(format!("{name}({x:?}): node {want:?}, oxs {ours:?}"));
        }
      }
      let want = got[unary.len()];
      let ours = atan2(*x, 0.75 - x);
      if differs(ours, want) {
        bad.push(format!(
          "atan2({x:?}, {:?}): node {want:?}, oxs {ours:?}",
          0.75 - x
        ));
      }
    }
    if via_host {
      // The probes caught this build, so folding asks Node and these differences never show.
      eprintln!(
        "this Node is a fused build: {} of its answers differ from the ports",
        bad.len()
      );
      return;
    }
    assert!(
      bad.is_empty(),
      "{} differ from Node, and MATH_PROBES did not catch it:\n{}",
      bad.len(),
      bad[..bad.len().min(30)].join("\n")
    );
  }
}
