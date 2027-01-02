//! Apply JavaScript coercion and short-circuiting rules.

use super::*;

impl<'s, 'p, 'a> Eval<'s, 'p, 'a> {
  pub(super) fn unary(&mut self, u: &UnaryExpression<'a>) -> Res<Option<Val>> {
    if u.operator == UnaryOperator::Void {
      return Ok(Some(Val::Undefined));
    }
    if u.operator == UnaryOperator::Typeof
      && matches!(
        u.argument.without_parentheses(),
        Expression::ArrowFunctionExpression(_)
          | Expression::FunctionExpression(_)
          | Expression::ClassExpression(_)
      )
    {
      return Ok(Some(Val::Str("function".into())));
    }
    let Some(v) = self.eval(&u.argument)? else {
      return Ok(None);
    };
    let ps = |f: &str, e: &str| self.proxy_hash(f, e);
    Ok(Some(match u.operator {
      UnaryOperator::LogicalNot => Val::Bool(!v.truthy()),
      UnaryOperator::UnaryPlus => Val::Num(to_number(&to_primitive(&v, &ps))),
      UnaryOperator::UnaryNegation => Val::Num(-to_number(&to_primitive(&v, &ps))),
      UnaryOperator::BitwiseNot => {
        Val::Num(f64::from(!to_int32(to_number(&to_primitive(&v, &ps)))))
      },
      UnaryOperator::Typeof => Val::Str(v.type_of().into()),
      UnaryOperator::Void => Val::Undefined,
      UnaryOperator::Delete => return self.fail(unsupported_operator("delete"), Some(sp(u.span))),
    }))
  }

  pub(super) fn binary(&mut self, b: &BinaryExpression<'a>) -> Res<Option<Val>> {
    let Some(l) = self.eval(&b.left)? else {
      return Ok(None);
    };
    let Some(r) = self.eval(&b.right)? else {
      return Ok(None);
    };
    let ps = |f: &str, e: &str| self.proxy_hash(f, e);
    let num = |v: &Val| to_number(&to_primitive(v, &ps));
    use BinaryOperator as B;
    Ok(Some(match b.operator {
      B::Addition => {
        let (pl, pr) = (to_primitive(&l, &ps), to_primitive(&r, &ps));
        if matches!(pl, Val::Str(_)) || matches!(pr, Val::Str(_)) {
          let mut s = js_str(&pl, &ps);
          let r = js_str(&pr, &ps);
          builtins::check_joined_len([s.as_str(), r.as_str()].into_iter())?;
          s.push_str(&r);
          Val::joined(s)
        } else {
          Val::Num(to_number(&pl) + to_number(&pr))
        }
      },
      B::Subtraction => Val::Num(num(&l) - num(&r)),
      B::Multiplication => Val::Num(num(&l) * num(&r)),
      B::Division => Val::Num(num(&l) / num(&r)),
      B::Remainder => {
        let (x, y) = (num(&l), num(&r));
        Val::Num(if y.is_infinite() && x.is_finite() {
          x
        } else {
          x % y
        })
      },
      B::Exponential => Val::Num(js_pow(num(&l), num(&r))),
      B::LessThan => Val::Bool(less_than(&l, &r, &ps) == Some(true)),
      B::GreaterThan => Val::Bool(less_than(&r, &l, &ps) == Some(true)),
      B::LessEqualThan => Val::Bool(less_than(&r, &l, &ps) == Some(false)),
      B::GreaterEqualThan => Val::Bool(less_than(&l, &r, &ps) == Some(false)),
      B::Equality => Val::Bool(loose_eq(&l, &r, &ps)),
      // Babel's evaluator implements `!=` as `!==`.
      B::Inequality | B::StrictInequality => Val::Bool(!strict_eq(&l, &r)),
      B::StrictEquality => Val::Bool(strict_eq(&l, &r)),
      B::BitwiseOR => Val::Num(f64::from(to_int32(num(&l)) | to_int32(num(&r)))),
      B::BitwiseAnd => Val::Num(f64::from(to_int32(num(&l)) & to_int32(num(&r)))),
      B::BitwiseXOR => Val::Num(f64::from(to_int32(num(&l)) ^ to_int32(num(&r)))),
      B::ShiftLeft => Val::Num(f64::from(
        to_int32(num(&l)).wrapping_shl(to_uint32(num(&r)) & 31),
      )),
      B::ShiftRight => Val::Num(f64::from(to_int32(num(&l)) >> (to_uint32(num(&r)) & 31))),
      B::ShiftRightZeroFill => Val::Num(f64::from(to_uint32(num(&l)) >> (to_uint32(num(&r)) & 31))),
      B::In => {
        let key = js_str(&l, &ps);
        match &r {
          Val::Obj(o) => Val::Bool(o.contains_key(&key)),
          Val::Arr(a) => Val::Bool(a.has_own(&key)),
          Val::Closure(..) => Val::Bool(
            builtins::has_method(&r, &key) || !matches!(self.get_prop(&r, &key)?, Val::Undefined),
          ),
          Val::VarsProxy(..) | Val::JsFn(_) => Val::Bool(false),
          v => {
            return builtins::type_error(format!(
              "Cannot use 'in' operator to search for '{}' in {}",
              crate::value::v8_name(&l, &ps),
              js_str(v, &ps)
            ));
          },
        }
      },
      B::Instanceof => match &r {
        Val::JsFn(_) | Val::Closure(..) => Val::Bool(false),
        r if r.is_primitive() => {
          return builtins::type_error("Right-hand side of 'instanceof' is not an object".into());
        },
        _ => return builtins::type_error("Right-hand side of 'instanceof' is not callable".into()),
      },
    }))
  }

  pub(super) fn logical(&mut self, l: &LogicalExpression<'a>) -> Res<Option<Val>> {
    // Babel evaluates both sides, each with its own confidence.
    let (left, ld) = self.sub_eval(&l.left)?;
    // An unexecuted read does not introduce a dependency on another variable.
    if self.var_reads.is_some()
      && let Some(v) = &left
      && match l.operator {
        LogicalOperator::Or => v.truthy(),
        LogicalOperator::And => !v.truthy(),
        LogicalOperator::Coalesce => !matches!(v, Val::Null | Val::Undefined),
      }
    {
      return Ok(left);
    }
    let (right, rd) = self.sub_eval(&l.right)?;
    let decided = match (&left, l.operator) {
      (Some(lv), LogicalOperator::Or) if lv.truthy() || right.is_some() => Some(if lv.truthy() {
        lv.clone()
      } else {
        right.clone().unwrap()
      }),
      (Some(lv), LogicalOperator::And) if !lv.truthy() || right.is_some() => {
        Some(if !lv.truthy() {
          lv.clone()
        } else {
          right.clone().unwrap()
        })
      },
      (Some(lv), LogicalOperator::Coalesce) => {
        let nullish = matches!(lv, Val::Null | Val::Undefined);
        // `!!(left ?? rightConfident)`: a falsy non-nullish left fails, as in Babel.
        if (nullish && right.is_some()) || (!nullish && lv.truthy()) {
          Some(if nullish {
            right.clone().unwrap()
          } else {
            lv.clone()
          })
        } else {
          None
        }
      },
      _ => None,
    };
    if let Some(v) = decided {
      return Ok(Some(v));
    }
    if left.is_none() {
      let reason = ld.map(|d| d.reason).unwrap_or(UNKNOWN_ERROR.into());
      return self.fail(reason, Some(sp(l.left.without_parentheses().span())));
    }
    if right.is_none() {
      let reason = rd.map(|d| d.reason).unwrap_or(UNKNOWN_ERROR.into());
      return self.fail(reason, Some(sp(l.right.without_parentheses().span())));
    }
    self.fail(UNKNOWN_ERROR, Some(sp(l.span)))
  }
}
