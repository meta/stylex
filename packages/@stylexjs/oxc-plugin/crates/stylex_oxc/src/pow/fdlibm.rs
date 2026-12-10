//! `pow` as Node computes it: fdlibm's `e_pow.c`, as V8 adapted it
//! (`src/base/ieee754.cc`, `base::ieee754::pow`), so a folded `**` or
//! `Math.pow` rounds as Babel's evaluation does. Ported from #2008
//! (`crates/stylex-js/src/fdlibm_pow.rs`).
//
// ====================================================
// Copyright (C) 1993 by Sun Microsystems, Inc. All rights reserved.
//
// Developed at SunSoft, a Sun Microsystems, Inc. business.
// Permission to use, copy, modify, and distribute this
// software is freely granted, provided that this notice
// is preserved.
// ====================================================
//
// The original source code covered by the above license above has been
// modified significantly by Google Inc.
// Copyright 2016 the V8 project authors. All rights reserved.

fn high(d: f64) -> i32 {
  (d.to_bits() >> 32) as u32 as i32
}

fn low(d: f64) -> u32 {
  d.to_bits() as u32
}

fn with_high(d: f64, v: i32) -> f64 {
  f64::from_bits((d.to_bits() & 0x0000_0000_FFFF_FFFF) | (u64::from(v as u32) << 32))
}

fn with_low(d: f64, v: u32) -> f64 {
  f64::from_bits((d.to_bits() & 0xFFFF_FFFF_0000_0000) | u64::from(v))
}

/// `scalbn` (musl's): `x * 2^n`, rounded once.
fn scalbn(x: f64, mut n: i32) -> f64 {
  let mut y = x;
  if n > 1023 {
    y *= f64::from_bits(0x7FE0_0000_0000_0000); // 2^1023
    n -= 1023;
    if n > 1023 {
      y *= f64::from_bits(0x7FE0_0000_0000_0000);
      n -= 1023;
      if n > 1023 {
        n = 1023;
      }
    }
  } else if n < -1022 {
    // 2^-1022 * 2^53: no double rounding into the subnormals.
    let factor = f64::from_bits(0x0010_0000_0000_0000) * f64::from_bits(0x4340_0000_0000_0000);
    y *= factor;
    n += 1022 - 53;
    if n < -1022 {
      y *= factor;
      n += 1022 - 53;
      if n < -1022 {
        n = -1022;
      }
    }
  }
  y * f64::from_bits(((0x3ff + n) as u64) << 52)
}

/// fdlibm's `pow(x, y)`.
pub(crate) fn pow(x: f64, y: f64) -> f64 {
  pow_impl(x, y, false)
}

/// fdlibm's `pow(x, y)` as GCC compiles it with fused multiply-adds
/// (`-ffp-contract=fast` with FMA): each multiplication whose only uses are
/// additions is fused into the first of them. Some Node builds run this.
pub(crate) fn pow_fused(x: f64, y: f64) -> f64 {
  pow_impl(x, y, true)
}

#[allow(
  clippy::approx_constant,
  clippy::excessive_precision,
  clippy::many_single_char_names,
  clippy::needless_late_init
)]
fn pow_impl(x: f64, y: f64, fused: bool) -> f64 {
  // a*b + c, c - a*b and a*b - c, fused or not.
  let ma = |a: f64, b: f64, c: f64| if fused { a.mul_add(b, c) } else { a * b + c };
  let nma = |a: f64, b: f64, c: f64| if fused { (-a).mul_add(b, c) } else { c - a * b };
  let ms = |a: f64, b: f64, c: f64| if fused { a.mul_add(b, -c) } else { a * b - c };
  const BP: [f64; 2] = [1.0, 1.5];
  const DP_H: [f64; 2] = [0.0, 5.84962487220764160156e-01];
  const DP_L: [f64; 2] = [0.0, 1.35003920212974897128e-08];
  const ZERO: f64 = 0.0;
  const ONE: f64 = 1.0;
  const TWO: f64 = 2.0;
  const TWO53: f64 = 9007199254740992.0;
  const HUGE: f64 = 1.0e300;
  const TINY: f64 = 1.0e-300;
  const L1: f64 = 5.99999999999994648725e-01;
  const L2: f64 = 4.28571428578550184252e-01;
  const L3: f64 = 3.33333329818377432918e-01;
  const L4: f64 = 2.72728123808534006489e-01;
  const L5: f64 = 2.30660745775561754067e-01;
  const L6: f64 = 2.06975017800338417784e-01;
  const P1: f64 = 1.66666666666666019037e-01;
  const P2: f64 = -2.77777777770155933842e-03;
  const P3: f64 = 6.61375632143793436117e-05;
  const P4: f64 = -1.65339022054652515390e-06;
  const P5: f64 = 4.13813679705723846039e-08;
  const LG2: f64 = 6.93147180559945286227e-01;
  const LG2_H: f64 = 6.93147182464599609375e-01;
  const LG2_L: f64 = -1.90465429995776804525e-09;
  const OVT: f64 = 8.0085662595372944372e-0017;
  const CP: f64 = 9.61796693925975554329e-01;
  const CP_H: f64 = 9.61796700954437255859e-01;
  const CP_L: f64 = -7.02846165095275826516e-09;
  const IVLN2: f64 = 1.44269504088896338700e+00;
  const IVLN2_H: f64 = 1.44269502162933349609e+00;
  const IVLN2_L: f64 = 1.92596299112661746887e-08;

  let (hx, lx) = (high(x), low(x));
  let (hy, ly) = (high(y), low(y));
  let mut ix = hx & 0x7fff_ffff;
  let iy = hy & 0x7fff_ffff;

  // y == zero: x**0 = 1
  if (iy as u32 | ly) == 0 {
    return ONE;
  }

  // +-NaN return x + y
  if ix > 0x7ff0_0000
    || (ix == 0x7ff0_0000 && lx != 0)
    || iy > 0x7ff0_0000
    || (iy == 0x7ff0_0000 && ly != 0)
  {
    return x + y;
  }

  // yisint: 0 not an integer, 1 an odd integer, 2 an even integer (for x < 0).
  let mut yisint = 0;
  if hx < 0 {
    if iy >= 0x4340_0000 {
      yisint = 2;
    } else if iy >= 0x3ff0_0000 {
      let k = (iy >> 20) - 0x3ff;
      if k > 20 {
        let j = (ly >> (52 - k)) as i32;
        if j.wrapping_shl((52 - k) as u32) == ly as i32 {
          yisint = 2 - (j & 1);
        }
      } else if ly == 0 {
        let j = iy >> (20 - k);
        if j.wrapping_shl((20 - k) as u32) == iy {
          yisint = 2 - (j & 1);
        }
      }
    }
  }

  // special value of y
  if ly == 0 {
    if iy == 0x7ff0_0000 {
      // y is +-inf
      if ((ix - 0x3ff0_0000) as u32 | lx) == 0 {
        return f64::NAN; // inf**+-1 is NaN (fdlibm's y - y)
      } else if ix >= 0x3ff0_0000 {
        return if hy >= 0 { y } else { ZERO };
      } else {
        return if hy < 0 { -y } else { ZERO };
      }
    }
    if iy == 0x3ff0_0000 {
      // y is +-1
      return if hy < 0 { ONE / x } else { x };
    }
    if hy == 0x4000_0000 {
      return x * x; // y is 2
    }
    if hy == 0x3fe0_0000 && hx >= 0 {
      return x.sqrt(); // y is 0.5, x >= +0
    }
  }

  let mut ax = x.abs();
  // special value of x
  if lx == 0 && (ix == 0x7ff0_0000 || ix == 0 || ix == 0x3ff0_0000) {
    let mut z = ax; // x is +-0, +-inf, +-1
    if hy < 0 {
      z = ONE / z;
    }
    if hx < 0 {
      if ((ix - 0x3ff0_0000) | yisint) == 0 {
        z = f64::NAN; // (-1)**non-int is NaN
      } else if yisint == 1 {
        z = -z;
      }
    }
    return z;
  }

  let mut n: i32 = (hx >> 31) + 1;

  // (x<0)**(non-int) is NaN
  if (n | yisint) == 0 {
    return f64::NAN;
  }

  let mut s = ONE;
  if (n | (yisint - 1)) == 0 {
    s = -ONE; // (-ve)**(odd int)
  }

  let t1: f64;
  let t2: f64;
  if iy > 0x41e0_0000 {
    // |y| > 2**31
    if iy > 0x43f0_0000 {
      // |y| > 2**64, must o/uflow
      if ix <= 0x3fef_ffff {
        return if hy < 0 { HUGE * HUGE } else { TINY * TINY };
      }
      if ix >= 0x3ff0_0000 {
        return if hy > 0 { HUGE * HUGE } else { TINY * TINY };
      }
    }
    // over/underflow if x is not close to one
    if ix < 0x3fef_ffff {
      return if hy < 0 {
        s * HUGE * HUGE
      } else {
        s * TINY * TINY
      };
    }
    if ix > 0x3ff0_0000 {
      return if hy > 0 {
        s * HUGE * HUGE
      } else {
        s * TINY * TINY
      };
    }
    // |1-x| is tiny <= 2**-20: log(x) by x-x^2/2+x^3/3-x^4/4
    let t = ax - ONE;
    let w = (t * t) * nma(t, nma(t, 0.25, 0.3333333333333333333333), 0.5);
    let v = ms(t, IVLN2_L, w * IVLN2);
    t1 = with_low(ma(IVLN2_H, t, v), 0);
    t2 = v - nma(IVLN2_H, t, t1);
  } else {
    n = 0;
    // subnormal x
    if ix < 0x0010_0000 {
      ax *= TWO53;
      n -= 53;
      ix = high(ax);
    }
    n += (ix >> 20) - 0x3ff;
    let j = ix & 0x000f_ffff;
    // determine interval
    ix = j | 0x3ff0_0000;
    let k: usize;
    if j <= 0x3988E {
      k = 0;
    } else if j < 0xBB67A {
      k = 1;
    } else {
      k = 0;
      n += 1;
      ix -= 0x0010_0000;
    }
    ax = with_high(ax, ix);

    // ss = s_h + s_l = (x-1)/(x+1) or (x-1.5)/(x+1.5)
    let u = ax - BP[k];
    let v = ONE / (ax + BP[k]);
    let ss = u * v;
    let s_h = with_low(ss, 0);
    // t_h = ax + bp[k] High
    let t_h = with_high(
      ZERO,
      ((ix >> 1) | 0x2000_0000) + 0x0008_0000 + ((k as i32) << 18),
    );
    let t_l = ax - (t_h - BP[k]);
    let s_l = v * nma(s_h, t_l, nma(s_h, t_h, u));
    // log(ax)
    let s2 = ss * ss;
    let mut r = s2 * s2 * ma(s2, ma(s2, ma(s2, ma(s2, ma(s2, L6, L5), L4), L3), L2), L1);
    r = ma(s_l, s_h + ss, r);
    // s2 = s_h * s_h
    let t_h = with_low(ma(s_h, s_h, 3.0) + r, 0);
    let t_l = r - nma(s_h, s_h, t_h - 3.0);
    // u + v = ss * (1 + ...), u = s_h * t_h
    let v = ma(s_l, t_h, t_l * ss);
    // 2/(3log2) * (ss + ...)
    let p_h = with_low(ma(s_h, t_h, v), 0);
    let p_l = v - nma(s_h, t_h, p_h);
    // z_h = cp_h * p_h
    let z_l = ma(CP_L, p_h, p_l * CP) + DP_L[k];
    // log2(ax) = (ss + ..) * 2/(3*log2) = n + dp_h + z_h + z_l
    let t = f64::from(n);
    t1 = with_low((ma(CP_H, p_h, z_l) + DP_H[k]) + t, 0);
    t2 = z_l - nma(CP_H, p_h, (t1 - t) - DP_H[k]);
  }

  // split up y into y1 + y2 and compute (y1 + y2) * (t1 + t2)
  let y1 = with_low(y, 0);
  let p_l = ma(y - y1, t1, y * t2);
  let mut p_h = y1 * t1;
  let mut z = p_l + p_h;
  let j = high(z);
  let i = low(z) as i32;
  if j >= 0x4090_0000 {
    // z >= 1024
    if ((j - 0x4090_0000) | i) != 0 || p_l + OVT > z - p_h {
      return s * HUGE * HUGE; // overflow
    }
  } else if (j & 0x7fff_ffff) >= 0x4090_cc00 {
    // z <= -1075
    if (j.wrapping_sub(0xc090_cc00_u32 as i32) | i) != 0 || p_l <= z - p_h {
      return s * TINY * TINY; // underflow
    }
  }

  // compute 2**(p_h + p_l)
  let i = j & 0x7fff_ffff;
  let mut k = (i >> 20) - 0x3ff;
  n = 0;
  if i > 0x3fe0_0000 {
    // |z| > 0.5: n = [z + 0.5]
    n = j.wrapping_add(0x0010_0000 >> (k + 1));
    k = ((n & 0x7fff_ffff) >> 20) - 0x3ff;
    let t = with_high(ZERO, n & !(0x000f_ffff >> k));
    n = ((n & 0x000f_ffff) | 0x0010_0000) >> (20 - k);
    if j < 0 {
      n = -n;
    }
    p_h -= t;
  }
  let t = with_low(p_l + p_h, 0);
  // u = t * lg2_h
  let v = ma(p_l - (t - p_h), LG2, t * LG2_L);
  z = ma(t, LG2_H, v);
  let w = v - nma(t, LG2_H, z);
  let t = z * z;
  let t1 = nma(t, ma(t, ma(t, ma(t, ma(t, P5, P4), P3), P2), P1), z);
  let r = (z * t1) / ((t1 - TWO) - ma(z, w, w));
  z = ONE - (r - z);
  let mut j = high(z);
  j = j.wrapping_add(((n as u32) << 20) as i32);
  if (j >> 20) <= 0 {
    z = scalbn(z, n); // subnormal output
  } else {
    let tmp = high(z);
    z = with_high(z, tmp.wrapping_add(((n as u32) << 20) as i32));
  }
  s * z
}
