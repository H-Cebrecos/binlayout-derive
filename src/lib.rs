use proc_macro::TokenStream;
use quote::format_ident;
use quote::quote;
use syn::Ident;
use syn::{Data, DeriveInput, Fields, LitInt, parenthesized, parse_macro_input, token};

#[proc_macro_derive(BinLayout)]
pub fn derive_binlayout(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let struct_name = input.ident;

    // Check for #[repr(C)]
    let mut repr_c = false;
    let mut repr_packed = None::<usize>;
    for attr in &input.attrs {
        if attr.path().is_ident("repr") {
            _ = attr.parse_nested_meta(|meta| {
                // #[repr(C)]
                if meta.path.is_ident("C") {
                    repr_c = true;
                    return Ok(());
                }

                // #[repr(packed)] or #[repr(packed(N))], omitted N means 1
                if meta.path.is_ident("packed") {
                    if meta.input.peek(token::Paren) {
                        let content;
                        parenthesized!(content in meta.input);
                        let lit: LitInt = content.parse()?;
                        let n: usize = lit.base10_parse()?;
                        repr_packed = Some(n);
                    } else {
                        repr_packed = Some(1);
                    }
                    return Ok(());
                }

                Ok(())
            });
        }
    }

    if !repr_c {
        return syn::Error::new(
            struct_name.span(),
            "BinLayout requires #[repr(C)] on the struct",
        )
        .to_compile_error()
        .into();
    }

    // Ensure it's a named struct
    let fields = match input.data {
        Data::Struct(data_struct) => match data_struct.fields {
            Fields::Named(fields_named) => fields_named.named,
            _ => {
                return syn::Error::new(
                    struct_name.span(),
                    "BinLayout only supports structs with named fields",
                )
                .to_compile_error()
                .into();
            }
        },
        _ => {
            return syn::Error::new(struct_name.span(), "BinLayout only supports structs")
                .to_compile_error()
                .into();
        }
    };

    let parse_fields: Vec<_> = fields
        .iter()
        .map(|field| {
            let name = &field.ident;
            let ty = &field.ty;

            match ty {
                syn::Type::Path(type_path) => {
                    let segment = type_path.path.segments.last().unwrap();
                    let ident = segment.ident.to_string();

                    let (read_fn, size): (Ident, usize) = match ident.as_str() {
                        "u8" => (format_ident!("read_u8"), 1),
                        "u16" => (format_ident!("read_u16"), 2),
                        "u32" => (format_ident!("read_u32"), 4),
                        "u64" => (format_ident!("read_u64"), 8),
                        _ => panic!("unsupported type in BinLayout: {}", ident),
                    };

                    quote! {
                        #name: binlayout::#read_fn(
                            &bytes[
                                core::mem::offset_of!(Self, #name)
                                ..core::mem::offset_of!(Self, #name) + #size
                            ],
                            endian
                        )
                    }
                }

                syn::Type::Array(type_array) => {
                    // Extract element type
                    let elem = &type_array.elem;

                    // Ensure it's u8
                    let is_u8 = matches!(
                        &**elem,
                        syn::Type::Path(p) if p.path.segments.last().unwrap().ident == "u8"
                    );

                    if !is_u8 {
                        panic!("only [u8; N] is supported");
                    }

                    // Extract N
                    let len = &type_array.len;

                    quote! {
                        #name: binlayout::read_slice::< #len >(
                            &bytes[
                                core::mem::offset_of!(Self, #name)
                                ..core::mem::offset_of!(Self, #name) + #len
                            ]
                        )
                    }
                }

                _ => panic!("unsupported type in BinLayout"),
            }
        })
        .collect();

    let write_fields: Vec<_> = fields
        .iter()
        .map(|field| {
            let name = &field.ident;
            let ty = &field.ty;

            match ty {
                syn::Type::Path(type_path) => {
                    let segment = type_path.path.segments.last().unwrap();
                    let ident = segment.ident.to_string();

                    let (write_fn, size): (Ident, usize) = match ident.as_str() {
                        "u8" => (format_ident!("write_u8"), 1),
                        "u16" => (format_ident!("write_u16"), 2),
                        "u32" => (format_ident!("write_u32"), 4),
                        "u64" => (format_ident!("write_u64"), 8),
                        _ => panic!("unsupported type in BinLayout: {}", ident),
                    };

                    let field_name = name.as_ref().unwrap();

                    quote! {
                        binlayout::#write_fn(
                            &mut bytes[
                                core::mem::offset_of!(Self, #field_name)
                                ..core::mem::offset_of!(Self, #field_name) + #size
                            ],
                            self.#field_name,
                            endian
                        );
                    }
                }

                syn::Type::Array(type_array) => {
                    let elem = &type_array.elem;

                    let is_u8 = matches!(
                        &**elem,
                        syn::Type::Path(p) if p.path.segments.last().unwrap().ident == "u8"
                    );

                    if !is_u8 {
                        panic!("only [u8; N] is supported");
                    }

                    let len = &type_array.len;
                    let field_name = name.as_ref().unwrap();

                    quote! {
                        binlayout::write_slice::<#len>(
                            &mut bytes[
                                core::mem::offset_of!(Self, #field_name)
                                ..core::mem::offset_of!(Self, #field_name) + #len
                            ],
                            &self.#field_name
                        );
                    }
                }

                _ => panic!("unsupported type in BinLayout"),
            }
        })
        .collect();

    // Generate empty impl
    let expanded = quote! {
        impl binlayout::BinLayout for #struct_name {
            fn parse(bytes: &[u8], endian: binlayout::Endian) -> Self {
                assert!(bytes.len() >= core::mem::size_of::<Self>());
                Self {
                    #(#parse_fields),*
                }
            }

            fn parse_ne(bytes: &[u8]) -> Self {
                assert!(bytes.len() >= core::mem::size_of::<Self>());
                Self::parse(bytes, binlayout::Endian::native())
            }

            fn write(&self, bytes: &mut [u8], endian: binlayout::Endian) {
                assert!(bytes.len() >= core::mem::size_of::<Self>());
                #(#write_fields)*
            }

            fn write_ne(&self, bytes: &mut [u8]) {
                assert!(bytes.len() >= core::mem::size_of::<Self>());
                self.write(bytes, binlayout::Endian::native());
            }
        }
    };

    TokenStream::from(expanded)
}
