//! Formatador de JSON minificado.
//!
//! Só mexe em espaços: preserva números, ordem e erros do original, e aceita
//! documentos incompletos (arquivos truncados) ou vários em sequência.

/// Devolve o texto formatado e se ele foi cortado por passar de `cap` bytes.
pub fn pretty(src: &str, cap: usize) -> (String, bool) {
    let mut out = String::with_capacity(src.len() + src.len() / 2);
    let mut depth = 0usize;
    let mut it = src.chars().peekable();
    let newline = |out: &mut String, depth: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n("  ", depth.min(64)));
    };
    while let Some(c) = it.next() {
        if out.len() > cap {
            return (out, true);
        }
        match c {
            '"' => {
                out.push(c);
                while let Some(c) = it.next() {
                    out.push(c);
                    match c {
                        '\\' => out.extend(it.next()),
                        '"' => break,
                        _ => {}
                    }
                }
            }
            '{' | '[' => {
                out.push(c);
                while it.next_if(|c| c.is_whitespace()).is_some() {}
                let close = if c == '{' { '}' } else { ']' };
                if it.next_if_eq(&close).is_some() {
                    out.push(close);
                } else {
                    depth += 1;
                    newline(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                newline(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(c);
                newline(&mut out, depth);
            }
            ':' => out.push_str(": "),
            '\n' if depth == 0 && !out.is_empty() && !out.ends_with('\n') => out.push('\n'),
            c if c.is_whitespace() => {}
            c => out.push(c),
        }
    }
    (out, false)
}
