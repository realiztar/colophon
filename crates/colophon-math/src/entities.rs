//! MathML's named characters (`&InvisibleTimes;`, `&PlusMinus;`…), which
//! XHTML+MathML documents may use through their DTD but XML parsers don't
//! know, as numeric references. The HTML 4 names (`&alpha;`, `&le;`) are
//! colophon-epub's `xml_compatible`; these are the ones MathML adds.

use std::borrow::Cow;

/// `text` with the MathML entity names it uses replaced by numeric
/// references. Borrows when there are none.
pub(crate) fn numeric(text: &str) -> Cow<'_, str> {
    if !text.contains('&') {
        return Cow::Borrowed(text);
    }
    let mut out: Option<String> = None;
    let mut last = 0;
    let mut from = 0;
    while let Some(rel) = text[from..].find('&') {
        let start = from + rel;
        from = start + 1;
        let Some(len) = text[start + 1..].find(|c: char| !c.is_ascii_alphanumeric()) else { break };
        let end = start + 1 + len;
        if len == 0 || text.as_bytes()[end] != b';' {
            continue;
        }
        let name = &text[start + 1..end];
        if let Some(&(_, code)) = NAMES.iter().find(|(n, _)| *n == name) {
            let buf = out.get_or_insert_with(|| String::with_capacity(text.len()));
            buf.push_str(&text[last..start]);
            buf.push_str(&format!("&#x{code:X};"));
            last = end + 1;
            from = last;
        }
    }
    match out {
        Some(mut buf) => {
            buf.push_str(&text[last..]);
            Cow::Owned(buf)
        }
        None => Cow::Borrowed(text),
    }
}

#[rustfmt::skip]
static NAMES: &[(&str, u32)] = &[
    ("ApplyFunction", 0x2061), ("af", 0x2061), ("InvisibleTimes", 0x2062), ("it", 0x2062),
    ("InvisibleComma", 0x2063), ("ic", 0x2063), ("PlusMinus", 0xB1), ("pm", 0xB1),
    ("MinusPlus", 0x2213), ("mp", 0x2213), ("mnplus", 0x2213), ("div", 0xF7), ("divide", 0xF7),
    ("CenterDot", 0xB7), ("centerdot", 0xB7), ("bull", 0x2022), ("ast", 0x2A), ("compfn", 0x2218),
    ("SmallCircle", 0x2218), ("leq", 0x2264), ("geq", 0x2265), ("lE", 0x2266), ("gE", 0x2267),
    ("leqslant", 0x2A7D), ("geqslant", 0x2A7E), ("les", 0x2A7D), ("ges", 0x2A7E),
    ("NotEqual", 0x2260), ("Congruent", 0x2261), ("ap", 0x2248), ("Tilde", 0x223C), ("sim", 0x223C),
    ("simeq", 0x2243), ("TildeEqual", 0x2243), ("TildeFullEqual", 0x2245), ("propto", 0x221D),
    ("Proportional", 0x221D), ("vprop", 0x221D), ("PartialD", 0x2202), ("Del", 0x2207),
    ("in", 0x2208), ("Element", 0x2208), ("NotElement", 0x2209), ("ReverseElement", 0x220B),
    ("subset", 0x2282), ("supset", 0x2283), ("subseteq", 0x2286), ("supseteq", 0x2287),
    ("subsetneq", 0x228A), ("supsetneq", 0x228B), ("Subset", 0x22D0), ("Supset", 0x22D1),
    ("Union", 0x22C3), ("Intersection", 0x22C2), ("bigcup", 0x22C3), ("bigcap", 0x22C2),
    ("wedge", 0x2227), ("vee", 0x2228), ("ForAll", 0x2200), ("Exists", 0x2203), ("exist", 0x2203),
    ("nexist", 0x2204), ("emptyset", 0x2205), ("varnothing", 0x2205),
    ("RightArrow", 0x2192), ("LeftArrow", 0x2190), ("LeftRightArrow", 0x2194), ("rightarrow", 0x2192),
    ("leftarrow", 0x2190), ("leftrightarrow", 0x2194), ("Rightarrow", 0x21D2), ("Leftarrow", 0x21D0),
    ("Leftrightarrow", 0x21D4), ("DoubleRightArrow", 0x21D2), ("DoubleLeftArrow", 0x21D0),
    ("DoubleLeftRightArrow", 0x21D4), ("Implies", 0x21D2), ("iff", 0x21D4), ("UpArrow", 0x2191),
    ("DownArrow", 0x2193), ("mapsto", 0x21A6), ("map", 0x21A6), ("RightTeeArrow", 0x21A6),
    ("longrightarrow", 0x27F6), ("LongRightArrow", 0x27F6), ("longleftarrow", 0x27F5),
    ("LongLeftArrow", 0x27F5), ("Longrightarrow", 0x27F9), ("Longleftarrow", 0x27F8),
    ("xrarr", 0x27F6), ("xlarr", 0x27F5), ("xrArr", 0x27F9), ("hookrightarrow", 0x21AA),
    ("rightharpoonup", 0x21C0), ("rlhar", 0x21CC), ("langle", 0x27E8), ("rangle", 0x27E9),
    ("LeftAngleBracket", 0x27E8), ("RightAngleBracket", 0x27E9), ("LeftCeiling", 0x2308),
    ("RightCeiling", 0x2309), ("LeftFloor", 0x230A), ("RightFloor", 0x230B), ("lbrack", 0x5B),
    ("rbrack", 0x5D), ("lsqb", 0x5B), ("rsqb", 0x5D), ("lbrace", 0x7B), ("rbrace", 0x7D),
    ("lcub", 0x7B), ("rcub", 0x7D), ("lpar", 0x28), ("rpar", 0x29), ("verbar", 0x7C), ("vert", 0x7C),
    ("VerticalLine", 0x7C), ("VerticalBar", 0x2223), ("mid", 0x2223), ("smid", 0x2223),
    ("Verbar", 0x2016), ("Vert", 0x2016), ("DoubleVerticalBar", 0x2225), ("parallel", 0x2225),
    ("par", 0x2225), ("npar", 0x2226), ("nmid", 0x2224), ("perp", 0x22A5), ("bottom", 0x22A5),
    ("UpTee", 0x22A5), ("top", 0x22A4), ("DownTee", 0x22A4), ("vdash", 0x22A2), ("RightTee", 0x22A2),
    ("models", 0x22A7), ("vDash", 0x22A8), ("mldr", 0x2026), ("ctdot", 0x22EF), ("cdots", 0x22EF),
    ("vellip", 0x22EE), ("vdots", 0x22EE), ("dtdot", 0x22F1), ("ddots", 0x22F1), ("utdot", 0x22F0),
    ("tprime", 0x2034), ("qprime", 0x2057), ("bprime", 0x2035), ("star", 0x2606), ("sstarf", 0x22C6),
    ("Star", 0x22C6), ("oplus", 0x2295), ("CirclePlus", 0x2295), ("ominus", 0x2296),
    ("CircleMinus", 0x2296), ("otimes", 0x2297), ("CircleTimes", 0x2297), ("odot", 0x2299),
    ("CircleDot", 0x2299), ("setminus", 0x2216), ("Backslash", 0x2216), ("smallsetminus", 0x2216),
    ("bsol", 0x5C), ("sol", 0x2F), ("ThinSpace", 0x2009), ("MediumSpace", 0x205F),
    ("ThickSpace", 0x2005), ("VeryThinSpace", 0x200A), ("NegativeThinSpace", 0x200B),
    ("NegativeMediumSpace", 0x200B), ("NegativeThickSpace", 0x200B),
    ("NegativeVeryThinSpace", 0x200B), ("ZeroWidthSpace", 0x200B), ("NonBreakingSpace", 0xA0),
    ("NoBreak", 0x2060), ("hairsp", 0x200A), ("numsp", 0x2007), ("puncsp", 0x2008),
    ("emsp13", 0x2004), ("emsp14", 0x2005), ("NewLine", 0x0A), ("Tab", 0x09),
    ("DifferentialD", 0x2146), ("dd", 0x2146), ("CapitalDifferentialD", 0x2145), ("DD", 0x2145),
    ("ExponentialE", 0x2147), ("ee", 0x2147), ("exponentiale", 0x2147), ("ImaginaryI", 0x2148),
    ("ii", 0x2148), ("Copf", 0x2102), ("Hopf", 0x210D), ("Nopf", 0x2115), ("Popf", 0x2119),
    ("Qopf", 0x211A), ("Ropf", 0x211D), ("Zopf", 0x2124), ("naturals", 0x2115), ("integers", 0x2124),
    ("rationals", 0x211A), ("reals", 0x211D), ("complexes", 0x2102), ("primes", 0x2119),
    ("Lscr", 0x2112), ("Hscr", 0x210B), ("Fscr", 0x2131), ("Escr", 0x2130), ("Bscr", 0x212C),
    ("Mscr", 0x2133), ("Rscr", 0x211B), ("Iscr", 0x2110), ("hbar", 0x210F), ("planck", 0x210F),
    ("hslash", 0x210F), ("plankv", 0x210F), ("planckh", 0x210E), ("ell", 0x2113), ("Re", 0x211C),
    ("Im", 0x2111), ("aleph", 0x2135), ("beth", 0x2136), ("wp", 0x2118), ("infty", 0x221E),
    ("OverBar", 0x203E), ("UnderBar", 0x5F), ("lowbar", 0x5F), ("OverBrace", 0x23DE),
    ("UnderBrace", 0x23DF), ("OverParenthesis", 0x23DC), ("UnderParenthesis", 0x23DD),
    ("OverBracket", 0x23B4), ("UnderBracket", 0x23B5), ("Hat", 0x5E), ("DiacriticalTilde", 0x2DC),
    ("caron", 0x2C7), ("Hacek", 0x2C7), ("breve", 0x2D8), ("Breve", 0x2D8), ("dot", 0x2D9),
    ("DiacriticalDot", 0x2D9), ("die", 0xA8), ("Dot", 0xA8), ("DoubleDot", 0xA8),
    ("DiacriticalAcute", 0xB4), ("grave", 0x60), ("DiacriticalGrave", 0x60), ("strns", 0xAF),
    ("Integral", 0x222B), ("iint", 0x222C), ("Int", 0x222C), ("iiint", 0x222D), ("tint", 0x222D),
    ("conint", 0x222E), ("oint", 0x222E), ("ContourIntegral", 0x222E), ("Conint", 0x222F),
    ("Sum", 0x2211), ("Product", 0x220F), ("coprod", 0x2210), ("Coproduct", 0x2210),
    ("Sqrt", 0x221A), ("ll", 0x226A), ("gg", 0x226B), ("Lt", 0x226A), ("Gt", 0x226B),
    ("nlt", 0x226E), ("ngt", 0x226F), ("nle", 0x2270), ("nge", 0x2271), ("prec", 0x227A),
    ("succ", 0x227B), ("preceq", 0x2AAF), ("succeq", 0x2AB0), ("angle", 0x2220),
    ("measuredangle", 0x2221), ("triangle", 0x25B5), ("epsi", 0x3F5), ("epsiv", 0x3B5),
    ("varepsilon", 0x3B5), ("straightepsilon", 0x3F5), ("phiv", 0x3D5), ("varphi", 0x3C6),
    ("straightphi", 0x3D5), ("thetav", 0x3D1), ("vartheta", 0x3D1), ("varpi", 0x3D6),
    ("rhov", 0x3F1), ("varrho", 0x3F1), ("sigmav", 0x3C2), ("varsigma", 0x3C2), ("kappav", 0x3F0),
    ("varkappa", 0x3F0), ("Gammad", 0x3DC), ("gammad", 0x3DD), ("digamma", 0x3DD),
    ("Dagger", 0x2021), ("colon", 0x3A), ("Colon", 0x2237), ("coloneq", 0x2254), ("Assign", 0x2254),
    ("colone", 0x2254), ("equals", 0x3D), ("plus", 0x2B), ("excl", 0x21), ("quest", 0x3F),
    ("percnt", 0x25), ("num", 0x23), ("dollar", 0x24), ("comma", 0x2C), ("period", 0x2E),
    ("semi", 0x3B), ("therefore", 0x2234), ("because", 0x2235), ("becaus", 0x2235),
    ("cong", 0x2245), ("approx", 0x2248), ("TripleDot", 0x20DB), ("vec", 0x20D7),
    ("circledast", 0x229B), ("boxplus", 0x229E), ("boxtimes", 0x22A0), ("triangleleft", 0x25C3),
    ("triangleright", 0x25B9), ("lhd", 0x22B2), ("rhd", 0x22B3), ("dagger", 0x2020), ("ddagger", 0x2021),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_become_numbers() {
        assert_eq!(numeric("a&InvisibleTimes;b &amp; c"), "a&#x2062;b &amp; c");
        assert_eq!(numeric("&unknown; &it"), "&unknown; &it");
        assert!(matches!(numeric("plain"), Cow::Borrowed(_)));
    }
}
