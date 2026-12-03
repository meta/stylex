use super::super::*;

pub(in super::super) fn evaluate<'a>(
  arr_path: &ArrayLit<'a>,
  state: &mut EvaluationState<'a>,
  traversal_state: &mut StateManager<'a>,
) -> Option<EvaluateResultValue<'a>> {
  let mut arr: Vec<EvaluateResultValue<'a>> = Vec::with_capacity(arr_path.elements.len());

  for elem in &arr_path.elements {
    // A hole is refused, and with the reference implementation's own words for
    // it.
    //
    // The reference implementation evaluates each *element path*, and the path
    // of a hole carries no node at all -- so it falls to the guard that reports
    // `PATH_WITHOUT_NODE`, the same one this evaluator's cache reports when
    // handed a path it cannot read. Both compilers therefore refuse a hole with
    // the same sentence, which is what makes the diagnostic portable.
    //
    // Refusing is the whole point rather than a formality: `elems` holds a
    // `None` for a hole, so skipping it shortens the array. `[1, , 3].length`
    // folded to `2` and `height: [, '2px']` folded to `height: 2px`, each a
    // value the source does not describe. In a dynamic style's body the refusal
    // is not even an error -- the value falls to the runtime, `height:
    // var(--x-height)`, which is what the reference implementation emits there.
    //
    // The hole has no authored node to underline, as in Babel's element path.
    if matches!(elem, ArrayExpressionElement::Elision(_)) {
      return deopt(
        &stylex_diagnostics::code_frame::unlocated_hole_fault(&state.builder()),
        state,
        &format!("{PATH_WITHOUT_NODE}\n"),
      );
    }

    // Preserve first-offending-element order in hole-containing source
    // literals. Hole-free bounded spreads retain the approved native extension.
    if let ArrayExpressionElement::SpreadElement(spread) = elem {
      let elem_expr = &spread.argument;
      let value = evaluate_with_functions(elem_expr, traversal_state, Rc::clone(&state.functions));
      if !value.confident {
        return deopt(
          elem_expr,
          state,
          value.reason.as_deref().unwrap_or(SPREAD_ELEMENT),
        );
      }
      let Some(value) = value.value else {
        return deopt(elem_expr, state, SPREAD_ELEMENT);
      };
      match super::super::iterable_values::iterable_values(&value, traversal_state) {
        Ok(Some(values)) => arr.extend(values),
        Ok(None) => return deopt(elem_expr, state, SPREAD_ELEMENT),
        Err(error) => return deopt(elem_expr, state, &error.message),
      }
      continue;
    }

    let Some(elem_expr) = elem.as_expression() else {
      continue;
    };

    let elem_value =
      evaluate_with_functions(elem_expr, traversal_state, Rc::clone(&state.functions));

    if !elem_value.confident {
      // The element's own refusal is carried up, rather than left for the
      // caller's catch-all to overwrite with `Unsupported expression:
      // ArrayExpression`. An element is evaluated under a fresh state, so its
      // reason reaches this one only by being copied across -- which is what
      // the reference implementation does here:
      // `elemValue.deopt && deopt(elemValue.deopt, state, elemValue.reason ??
      // 'unknown error')`.
      //
      // Without it a nested refusal is renamed after its container: `[[...xs]]`
      // reported `ArrayExpression` where upstream reports `SpreadElement`,
      // naming the node the author did not write instead of the one they did.
      //
      // The element itself stands in for a refusal that recorded no path, which
      // no refusal does: every path that clears confidence goes through `deopt`,
      // and `deopt` records the path with the reason. Written as a substitution
      // rather than as an arm because what is substituted is a report *position*
      // and never part of a folded answer -- the escape clause
      // `guidelines/stack/RUST.md` names for exactly this shape -- and an arm no
      // case can enter is a claim nothing checks.
      deopt(
        elem_value.deopt.unwrap_or(elem_expr),
        state,
        elem_value.reason.as_deref().unwrap_or("unknown error"),
      );

      return None;
    }

    let value = elem_value.value.unwrap_or(EvaluateResultValue::Null);

    arr.push(value);
  }

  Some(EvaluateResultValue::Vec(arr))
}
