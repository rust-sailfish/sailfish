use quote::quote;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use syn::visit_mut::VisitMut;
use syn::{Block, Expr, ExprBlock, LitStr, Macro, Stmt};

use crate::error::*;

macro_rules! matches_or_else {
    ($val:expr, $p:pat, $ok:expr, $else:expr) => {
        match $val {
            $p => $ok,
            _ => $else,
        }
    };
}

macro_rules! return_if_some {
    ($val:expr) => {
        if $val.is_some() {
            return;
        }
    };
}

pub type IncludeHandler<'h> = Arc<dyn 'h + Fn(&Path) -> Result<Block, Error>>;
#[derive(Clone)]
pub struct Resolver<'h> {
    include_handler: IncludeHandler<'h>,
}

impl<'h> Resolver<'h> {
    pub fn new() -> Self {
        Self {
            include_handler: Arc::new(|_| {
                Err(make_error!(ErrorKind::AnalyzeError(
                    "You cannot use `include` macro inside templates".to_owned()
                )))
            }),
        }
    }

    #[inline]
    pub fn include_handler(mut self, new: IncludeHandler<'h>) -> Resolver<'h> {
        self.include_handler = new;
        self
    }

    #[inline]
    pub fn resolve(
        &self,
        input_file: &Path,
        ast: &mut Block,
    ) -> Result<ResolveReport, Error> {
        let mut child = ResolverImpl {
            path_stack: vec![input_file.to_owned()],
            deps: Vec::new(),
            error: None,
            include_handler: Arc::clone(&self.include_handler),
        };
        child.visit_block_mut(ast);

        if let Some(e) = child.error {
            Err(e)
        } else {
            Ok(ResolveReport { deps: child.deps })
        }
    }
}

pub struct ResolveReport {
    pub deps: Vec<PathBuf>,
}

struct ResolverImpl<'h> {
    path_stack: Vec<PathBuf>,
    deps: Vec<PathBuf>,
    error: Option<Error>,
    include_handler: IncludeHandler<'h>,
}

fn is_absolute_include_path(path: &str) -> bool {
    let native_path = Path::new(path);
    if native_path.is_absolute() || native_path.has_root() {
        return true;
    }

    let bytes = path.as_bytes();
    if matches!(bytes.first(), Some(b'/') | Some(b'\\')) {
        return true;
    }

    bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
}

impl<'h> ResolverImpl<'h> {
    fn resolve_include(&mut self, mac: &Macro) -> Result<Expr, Error> {
        let arg = match syn::parse2::<LitStr>(mac.tokens.clone()) {
            Ok(l) => l.value(),
            Err(e) => {
                let mut e = Error::from(e);
                e.chains.push(ErrorKind::AnalyzeError(
                    "invalid arguments for `include` macro".to_owned(),
                ));
                return Err(e);
            }
        };

        // Absolute include paths escape the template tree: they are handed to
        // the include handler verbatim (and, for `.rs` includes, emitted verbatim
        // into rustc's `include!` macro), which allows reading arbitrary files
        // such as `include!("/etc/passwd")`. Relative paths are the only supported
        // form and are resolved against the current template's parent directory.
        if is_absolute_include_path(&arg) {
            let msg = format!(
                "absolute include paths are not allowed: {:?}",
                arg
            );
            return Err(make_error!(ErrorKind::AnalyzeError(msg)));
        }

        // resolve include! for rust file
        if arg.ends_with(".rs") {
            let absolute_path = self
                .path_stack
                .last()
                .unwrap()
                .parent()
                .unwrap()
                .join(arg);

            return if let Some(absolute_path_str) = absolute_path.to_str() {
                Ok(syn::parse2(quote! { include!(#absolute_path_str) }).unwrap())
            } else {
                let msg = format!(
                    "cannot include path with non UTF-8 character: {:?}",
                    absolute_path
                );
                Err(make_error!(ErrorKind::AnalyzeError(msg)))
            };
        }

        // resolve the template file path
        // TODO: How should arguments be interpreted on Windows?
        let child_template_file = self
            .path_stack
            .last()
            .unwrap()
            .parent()
            .unwrap()
            .join(arg);

        // parse and translate the child template
        let mut blk = (*self.include_handler)(&child_template_file).chain_err(|| {
            format!("Failed to include {:?}", child_template_file.clone())
        })?;

        self.path_stack.push(child_template_file);
        syn::visit_mut::visit_block_mut(self, &mut blk);

        let child_template_file = self.path_stack.pop().unwrap();
        if self.deps.iter().all(|p| p != &child_template_file) {
            self.deps.push(child_template_file);
        }

        Ok(Expr::Block(ExprBlock {
            attrs: Vec::new(),
            label: None,
            block: blk,
        }))
    }
}

impl<'h> VisitMut for ResolverImpl<'h> {
    fn visit_stmt_mut(&mut self, i: &mut Stmt) {
        return_if_some!(self.error);
        let sm = matches_or_else!(*i, Stmt::Macro(ref mut sm), sm, {
            syn::visit_mut::visit_stmt_mut(self, i);
            return;
        });

        if sm.mac.path.is_ident("include") {
            match self.resolve_include(&sm.mac) {
                Ok(e) => *i = Stmt::Expr(e, None),
                Err(e) => {
                    self.error = Some(e);
                }
            }
        }
    }

    fn visit_expr_mut(&mut self, i: &mut Expr) {
        return_if_some!(self.error);
        let em = matches_or_else!(*i, Expr::Macro(ref mut em), em, {
            syn::visit_mut::visit_expr_mut(self, i);
            return;
        });

        // resolve `include`
        if em.mac.path.is_ident("include") {
            match self.resolve_include(&em.mac) {
                Ok(e) => *i = e,
                Err(e) => {
                    self.error = Some(e);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn absolute_include_paths_are_rejected() {
        let handler: IncludeHandler<'static> = Arc::new(|_path: &Path| {
            unreachable!("include handler must not be invoked for absolute paths")
        });

        let mut resolver_impl = ResolverImpl {
            path_stack: vec![std::path::PathBuf::from("/root/template.stpl")],
            deps: Vec::new(),
            error: None,
            include_handler: handler,
        };

        for include_path in [
            "/abs/path.stpl",
            "/abs/path.rs",
            r"\abs\path.stpl",
            r"C:\abs\path.stpl",
            "C:/abs/path.stpl",
            r"\\server\share\path.stpl",
        ] {
            let lit = syn::LitStr::new(include_path, proc_macro2::Span::call_site());
            let mac = syn::parse2(quote! { include!(#lit) }).unwrap();
            let result = resolver_impl.resolve_include(&mac);
            assert!(
                result.is_err(),
                "absolute include must be rejected: {include_path}"
            );
        }
    }

    #[test]
    fn relative_include_path_joins_with_parent() {
        let captured = std::rc::Rc::new(std::cell::RefCell::new(None as Option<std::path::PathBuf>));
        let handler: IncludeHandler<'static> = Arc::new({
            let captured = std::rc::Rc::clone(&captured);
            move |path: &Path| {
                *captured.borrow_mut() = Some(path.to_path_buf());
                Ok(syn::parse2(quote! { {} }).unwrap())
            }
        });

        let mut resolver_impl = ResolverImpl {
            path_stack: vec![std::path::PathBuf::from("/root/templates/page.stpl")],
            deps: Vec::new(),
            error: None,
            include_handler: handler,
        };

        let mac: Macro = syn::parse2(quote! { include!("child.stpl") }).unwrap();
        let result = resolver_impl.resolve_include(&mac);
        assert!(
            result.is_ok(),
            "resolve_include failed: {:?}",
            result.err()
        );

        let captured_path = captured.borrow().clone().unwrap();
        assert_eq!(captured_path, std::path::PathBuf::from("/root/templates/child.stpl"));
    }
}
