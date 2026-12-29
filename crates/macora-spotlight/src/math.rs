//! Safe recursive-descent math evaluator for Spotlight instant calculations (zero eval/scripts).

/// Evaluate simple arithmetic expressions like `25 * 40`, `(120 + 30) / 5`, or `15% of 200`.
pub fn eval_math(input: &str) -> Option<f64> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Support `X% of Y`.
    if let Some((pct_s, rest)) = trimmed.split_once('%') {
        let rest_l = rest.trim().to_ascii_lowercase();
        if let Some(val_s) = rest_l.strip_prefix("of") {
            let pct = pct_s.trim().parse::<f64>().ok()?;
            let val = val_s.trim().parse::<f64>().ok()?;
            let res = (pct / 100.0) * val;
            return res.is_finite().then_some(res);
        }
    }

    // Must contain at least one digit and one operator to avoid echoing plain numbers.
    if !trimmed.chars().any(|c| c.is_ascii_digit())
        || !trimmed.chars().any(|c| matches!(c, '+' | '-' | '*' | '/' | '^' | '×' | '÷'))
    {
        return None;
    }

    let normalized = trimmed.replace('×', "*").replace('÷', "/");
    let mut parser = Parser::new(&normalized);
    let value = parser.parse_expr()?;
    parser.skip_ws();
    if !parser.is_eof() || !value.is_finite() {
        return None;
    }
    Some(value)
}

pub fn format_number(val: f64) -> String {
    if (val.fract()).abs() < 1e-9 && val.abs() < 1e15 {
        format!("{}", val.round() as i64)
    } else {
        let s = format!("{val:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied()
    }

    fn parse_expr(&mut self) -> Option<f64> {
        let mut lhs = self.parse_term()?;
        while let Some(op) = self.peek() {
            if op == b'+' || op == b'-' {
                self.pos += 1;
                let rhs = self.parse_term()?;
                lhs = if op == b'+' { lhs + rhs } else { lhs - rhs };
            } else {
                break;
            }
        }
        Some(lhs)
    }

    fn parse_term(&mut self) -> Option<f64> {
        let mut lhs = self.parse_power()?;
        while let Some(op) = self.peek() {
            if op == b'*' || op == b'/' {
                self.pos += 1;
                let rhs = self.parse_power()?;
                if op == b'/' && rhs.abs() < 1e-15 {
                    return None;
                }
                lhs = if op == b'*' { lhs * rhs } else { lhs / rhs };
            } else {
                break;
            }
        }
        Some(lhs)
    }

    fn parse_power(&mut self) -> Option<f64> {
        let base = self.parse_unary()?;
        if self.peek() == Some(b'^') {
            self.pos += 1;
            let exp = self.parse_power()?;
            Some(base.powf(exp))
        } else {
            Some(base)
        }
    }

    fn parse_unary(&mut self) -> Option<f64> {
        match self.peek()? {
            b'+' => {
                self.pos += 1;
                self.parse_unary()
            }
            b'-' => {
                self.pos += 1;
                Some(-self.parse_unary()?)
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Option<f64> {
        if self.peek()? == b'(' {
            self.pos += 1;
            let val = self.parse_expr()?;
            if self.peek()? != b')' {
                return None;
            }
            self.pos += 1;
            return Some(val);
        }
        let start = self.pos;
        let mut has_dot = false;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_digit() {
                self.pos += 1;
            } else if b == b'.' && !has_dot {
                has_dot = true;
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return None;
        }
        std::str::from_utf8(&self.bytes[start..self.pos])
            .ok()?
            .parse::<f64>()
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_arithmetic_and_percent() {
        assert_eq!(eval_math("25 * 40"), Some(1000.0));
        assert_eq!(eval_math("(120 + 30) / 5"), Some(30.0));
        assert_eq!(eval_math("2^10"), Some(1024.0));
        assert_eq!(eval_math("15% of 200"), Some(30.0));
        assert_eq!(eval_math("10 / 0"), None);
        assert_eq!(eval_math("notepad"), None);
        assert_eq!(format_number(1000.0), "1000");
        assert_eq!(format_number(3.5), "3.5");
    }
}
