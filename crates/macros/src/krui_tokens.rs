//! Serializes inline Rust `TokenStream` markup (`krui! { <div>...</div> }`) into canonical `.krui` source text.

use proc_macro2::{Delimiter, Group, Spacing, TokenStream as TokenStream2, TokenTree};

/// Converts inline brace markup tokens inside `krui! { ... }` into `.krui` HTML/template source text.
pub(crate) fn tokens_to_krui_markup(tokens: TokenStream2) -> String {
    let mut out = String::new();
    let mut state = TokenSerializer {
        out: &mut out,
        in_tag: false,
        just_opened_lt: false,
        prev_was_join_punct: false,
        needs_attr_space: false,
    };
    state.write_stream(tokens);
    out
}

struct TokenSerializer<'a> {
    out: &'a mut String,
    in_tag: bool,
    just_opened_lt: bool,
    prev_was_join_punct: bool,
    needs_attr_space: bool,
}

impl TokenSerializer<'_> {
    fn write_stream(&mut self, stream: TokenStream2) {
        let trees: Vec<TokenTree> = stream.into_iter().collect();
        let mut idx = 0;
        while idx < trees.len() {
            if matches!(&trees[idx], TokenTree::Punct(p) if p.as_char() == '<') {
                self.in_tag = true;
                self.just_opened_lt = true;
                self.prev_was_join_punct = true;
                self.needs_attr_space = false;
                self.out.push('<');
                idx += 1;
            } else if self.in_tag {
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
                self.in_tag = false;
                self.just_opened_lt = false;
                self.prev_was_join_punct = false;
                self.needs_attr_space = false;
                self.out.push('>');
                1
            }
            TokenTree::Punct(p)
                if p.as_char() == '/'
                    && trees
                        .get(idx + 1)
                        .is_some_and(|next| matches!(next, TokenTree::Punct(np) if np.as_char() == '>')) =>
            {
                if self.just_opened_lt {
                    self.out.push('/');
                    1
                } else {
                    self.out.push_str("/>");
                    self.in_tag = false;
                    self.just_opened_lt = false;
                    self.prev_was_join_punct = false;
                    self.needs_attr_space = false;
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
        if self.needs_attr_space && !self.prev_was_join_punct {
            self.out.push(' ');
        }
        self.out.push_str(token_text);
        self.just_opened_lt = false;
        self.prev_was_join_punct = false;
        self.needs_attr_space = true;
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
        self.just_opened_lt = false;
        self.prev_was_join_punct = matches!(ch, '/' | ':' | '-' | '=');
        if matches!(ch, '/' | ':' | '-' | '=') {
            self.needs_attr_space = false;
        }
    }

    fn write_tag_group(&mut self, g: &Group) {
        if g.delimiter() == Delimiter::Brace {
            if self.needs_attr_space && !self.prev_was_join_punct {
                self.out.push(' ');
            }
            self.out.push('{');
            self.out.push_str(&g.stream().to_string());
            self.out.push('}');
            self.just_opened_lt = false;
            self.prev_was_join_punct = false;
            self.needs_attr_space = true;
        } else {
            self.out.push_str(&g.to_string());
        }
    }
}
