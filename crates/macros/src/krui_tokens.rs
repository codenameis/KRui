//! Serializes inline Rust `TokenStream` markup (`krui! { <div>...</div> }`) into canonical `.krui` source text.

use proc_macro2::{Delimiter, Group, Spacing, TokenStream as TokenStream2, TokenTree};

/// Converts inline brace markup tokens inside `krui! { ... }` into `.krui` HTML/template source text.
pub(crate) fn tokens_to_krui_markup(tokens: TokenStream2) -> String {
    let mut out = String::new();
    let mut state = TokenSerializer {
        out: &mut out,
        mode: TagMode::Text,
    };
    state.write_stream(tokens);
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TagMode {
    Text,
    TagJustOpened,
    TagNoSpace,
    TagNeedsSpace,
}

struct TokenSerializer<'a> {
    out: &'a mut String,
    mode: TagMode,
}

impl TokenSerializer<'_> {
    fn write_stream(&mut self, stream: TokenStream2) {
        let trees: Vec<TokenTree> = stream.into_iter().collect();
        let mut idx = 0;
        while idx < trees.len() {
            if matches!(&trees[idx], TokenTree::Punct(p) if p.as_char() == '<') {
                self.mode = TagMode::TagJustOpened;
                self.out.push('<');
                idx += 1;
            } else if self.mode != TagMode::Text {
                idx += self.write_tag_token(&trees, idx);
            } else {
                self.write_text_token(&trees[idx]);
                idx += 1;
            }
        }
    }

    fn write_tag_token(&mut self, trees: &[TokenTree], idx: usize) -> usize {
        match &trees[idx] {
            TokenTree::Punct(p) if p.as_char() == '>' => {
                self.mode = TagMode::Text;
                self.out.push('>');
                1
            }
            TokenTree::Punct(p)
                if p.as_char() == '/'
                    && trees.get(idx + 1).is_some_and(
                        |next| matches!(next, TokenTree::Punct(np) if np.as_char() == '>'),
                    ) =>
            {
                if self.mode == TagMode::TagJustOpened {
                    self.out.push('/');
                    1
                } else {
                    self.out.push_str("/>");
                    self.mode = TagMode::Text;
                    2
                }
            }
            TokenTree::Punct(p) => {
                self.write_tag_punct(p);
                1
            }
            TokenTree::Ident(id) => {
                self.write_tag_atom(&id.to_string());
                1
            }
            TokenTree::Literal(lit) => {
                self.write_tag_atom(&lit.to_string());
                1
            }
            TokenTree::Group(g) => {
                self.write_tag_group(g);
                1
            }
        }
    }

    fn write_tag_atom(&mut self, token_text: &str) {
        if self.mode == TagMode::TagNeedsSpace {
            self.out.push(' ');
        }
        self.out.push_str(token_text);
        self.mode = TagMode::TagNeedsSpace;
    }

    fn write_text_token(&mut self, tree: &TokenTree) {
        match tree {
            TokenTree::Group(g) if g.delimiter() == Delimiter::Brace => {
                self.out.push('{');
                self.out.push_str(&g.stream().to_string());
                self.out.push('}');
            }
            TokenTree::Literal(lit) => {
                if let Ok(parsed) = syn::parse_str::<syn::LitStr>(&lit.to_string()) {
                    self.out.push_str(&parsed.value());
                } else {
                    if !self.out.ends_with(|c: char| c.is_whitespace() || c == '>') {
                        self.out.push(' ');
                    }
                    self.out.push_str(&lit.to_string());
                }
            }
            TokenTree::Ident(id) => {
                if !self.out.is_empty()
                    && !self.out.ends_with(|c: char| c.is_whitespace() || c == '>')
                {
                    self.out.push(' ');
                }
                self.out.push_str(&id.to_string());
            }
            TokenTree::Punct(p) => {
                if p.spacing() == Spacing::Alone
                    && !self.out.is_empty()
                    && !matches!(p.as_char(), '.' | ',' | '!' | '?' | ':' | ';')
                    && !self.out.ends_with(|c: char| c.is_whitespace() || c == '>')
                {
                    self.out.push(' ');
                }
                self.out.push(p.as_char());
            }
            TokenTree::Group(g) => {
                self.out.push_str(&g.to_string());
            }
        }
    }

    fn write_tag_punct(&mut self, p: &proc_macro2::Punct) {
        let ch = p.as_char();
        self.out.push(ch);
        if matches!(ch, '/' | ':' | '-' | '=') || self.mode == TagMode::TagJustOpened {
            self.mode = TagMode::TagNoSpace;
        }
    }

    fn write_tag_group(&mut self, g: &Group) {
        if g.delimiter() == Delimiter::Brace {
            if self.mode == TagMode::TagNeedsSpace {
                self.out.push(' ');
            }
            self.out.push('{');
            self.out.push_str(&g.stream().to_string());
            self.out.push('}');
            self.mode = TagMode::TagNeedsSpace;
        } else {
            self.out.push_str(&g.to_string());
        }
    }
}
