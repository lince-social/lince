use crate::host::Host;
use crate::stage::Stage;
use lince_wire::{EffectDiagnostic, UiEvent};

pub fn effect_diagnostics(found: &[lince_world::effect::Diagnostic]) -> Vec<EffectDiagnostic> {
    found
        .iter()
        .map(|d| EffectDiagnostic {
            line: d.line,
            column: d.column,
            message: d.message.as_str().into(),
        })
        .collect()
}

impl<H: Host> Stage<H> {
    pub fn effect_checked(
        &mut self,
        effect: u64,
        revision: u64,
        found: &[lince_world::effect::Diagnostic],
    ) {
        self.send_ui(UiEvent::EffectChecked {
            effect,
            revision,
            diagnostics: effect_diagnostics(found),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_world::effect::{EffectMode, check};

    #[test]
    fn a_failed_check_reaches_the_wire_with_its_lines_and_columns() {
        let source = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    var c = 0.0;\n    loop { c = c + 1.0; if c > 2.0 { break; } }\n    return vec4<f32>(c);\n}\n";
        let Err(found) = check(source, EffectMode::Flat) else {
            panic!("a loop is refused")
        };
        let wire = effect_diagnostics(&found);
        assert_eq!(wire.len(), found.len());
        assert!(
            wire.iter()
                .any(|d| d.line == Some(3) && d.column.is_some() && !d.message.is_empty()),
            "{wire:?}"
        );
        assert!(check("fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(uv, 0.0, 1.0); }\n", EffectMode::Flat).is_ok());
        assert!(effect_diagnostics(&[]).is_empty());
    }
}
