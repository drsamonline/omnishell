/// Lightweight recursive-descent expression evaluator for inline calculator (`2+2*2`, `(10+5)/3`, `2^10`).
pub fn eval_expr(input: &str) -> Result<f64, String> {
    let tokens = tokenize(input)?;
    if tokens.is_empty() {
        return Err("Empty expression".into());
    }
    let mut pos = 0;
    let val = parse_add_sub(&tokens, &mut pos)?;
    if pos != tokens.len() {
        return Err("Unexpected trailing token".into());
    }
    Ok(val)
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Op(char),
    LParen,
    RParen,
}

fn tokenize(s: &str) -> Result<Vec<Tok>, String> {
    let mut out = Vec::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_digit() || c == '.' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let num_str: String = chars[start..i].iter().collect();
            let num: f64 = num_str.parse().map_err(|_| "Invalid number".to_string())?;
            out.push(Tok::Num(num));
            continue;
        }
        match c {
            '+' | '-' | '*' | '/' | '%' | '^' => out.push(Tok::Op(c)),
            '(' => out.push(Tok::LParen),
            ')' => out.push(Tok::RParen),
            _ => return Err(format!("Unexpected char '{c}'")),
        }
        i += 1;
    }
    Ok(out)
}

fn parse_add_sub(t: &[Tok], p: &mut usize) -> Result<f64, String> {
    let mut lhs = parse_mul_div(t, p)?;
    while *p < t.len() {
        match t[*p] {
            Tok::Op('+') => { *p += 1; lhs += parse_mul_div(t, p)?; }
            Tok::Op('-') => { *p += 1; lhs -= parse_mul_div(t, p)?; }
            _ => break,
        }
    }
    Ok(lhs)
}

fn parse_mul_div(t: &[Tok], p: &mut usize) -> Result<f64, String> {
    let mut lhs = parse_pow(t, p)?;
    while *p < t.len() {
        match t[*p] {
            Tok::Op('*') => { *p += 1; lhs *= parse_pow(t, p)?; }
            Tok::Op('/') => {
                *p += 1;
                let rhs = parse_pow(t, p)?;
                if rhs == 0.0 { return Err("Division by zero".into()); }
                lhs /= rhs;
            }
            Tok::Op('%') => {
                *p += 1;
                let rhs = parse_pow(t, p)?;
                if rhs == 0.0 { return Err("Modulo by zero".into()); }
                lhs %= rhs;
            }
            _ => break,
        }
    }
    Ok(lhs)
}

fn parse_pow(t: &[Tok], p: &mut usize) -> Result<f64, String> {
    let base = parse_unary(t, p)?;
    if *p < t.len() && t[*p] == Tok::Op('^') {
        *p += 1;
        let exp = parse_pow(t, p)?;
        return Ok(base.powf(exp));
    }
    Ok(base)
}

fn parse_unary(t: &[Tok], p: &mut usize) -> Result<f64, String> {
    if *p < t.len() {
        if t[*p] == Tok::Op('-') { *p += 1; return Ok(-parse_unary(t, p)?); }
        if t[*p] == Tok::Op('+') { *p += 1; return parse_unary(t, p); }
    }
    parse_primary(t, p)
}

fn parse_primary(t: &[Tok], p: &mut usize) -> Result<f64, String> {
    if *p >= t.len() {
        return Err("Unexpected end".into());
    }
    match t[*p].clone() {
        Tok::Num(n) => { *p += 1; Ok(n) }
        Tok::LParen => {
            *p += 1;
            let v = parse_add_sub(t, p)?;
            if *p >= t.len() || t[*p] != Tok::RParen {
                return Err("Missing ')'".into());
            }
            *p += 1;
            Ok(v)
        }
        _ => Err("Expected number or '('".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_calc() {
        assert_eq!(eval_expr("2+2*2").unwrap(), 6.0);
        assert_eq!(eval_expr("(10 + 5) / 3").unwrap(), 5.0);
        assert_eq!(eval_expr("2^10").unwrap(), 1024.0);
        assert!(eval_expr("1/0").is_err());
    }

    #[test]
    fn test_calc_multibyte_utf8() {
        assert!(eval_expr("é+2").is_err());
        assert!(eval_expr("2+é").is_err());
        assert!(eval_expr("10.5€").is_err());
    }
}
