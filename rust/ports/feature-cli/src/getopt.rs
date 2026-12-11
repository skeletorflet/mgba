//! Port of the mingw-w64 `getopt_long` that mGBA builds against on Windows
//! (`include/mgba-util/platform/windows/getopt.h`).
//!
//! The C implementation keeps its state in globals (`optind`, `optarg`, `optreset`, ...). This
//! port makes that state a value owned by [`Getopt`], so parsing is re-entrant and one call never
//! observes another's leftovers.
//!
//! Behavior is preserved, including the details that matter to a byte-for-byte argument parser:
//!
//! - options and their arguments may be attached (`-Cfoo=1`, `-C foo=1`) or concatenated
//!   (`-12`, `-fh`);
//! - non-options are permuted behind the options and handed back through [`Getopt::nonopts`] in
//!   their original relative order;
//! - a lone `-` is a non-option and `--` terminates option parsing;
//! - long options may be abbreviated, and an abbreviation that matches two options with
//!   different interpretations is ambiguous;
//! - errors return the `?` option code (the C `BADCH`/`BADARG`) and append the same message the
//!   mingw parser prints to stderr, minus the `argv[0]: ` prefix, which is a global the port does
//!   not own.
//!
//! There is one deliberate difference: the C parser's `long_options` array can be overrun by
//! enough subparser options (`longOptions[128]` with no bounds check). The port grows instead.

/// A long option, the port of `struct option` / `struct mOption`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LongOption {
    /// Option name without leading hyphens.
    pub name: String,
    /// Whether the option requires an argument.
    pub has_arg: bool,
    /// Value reported to the caller; `0` (`'\0'`) means "report the long option by name".
    pub val: u8,
}

/// One result from [`Getopt::next`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Opt {
    /// A short option, or a long option that maps onto a short-equivalent value.
    Short { code: u8, arg: Option<String> },
    /// A long option whose value is `0`, i.e. the one the caller dispatches by name.
    Long {
        name: String,
        code: u8,
        arg: Option<String>,
    },
}

/// State machine equivalent to the mingw `getopt_internal` loop.
pub(crate) struct Getopt<'a> {
    argv: &'a [&'a str],
    /// Short option characters, with `:` after those that take an argument.
    options: Vec<u8>,
    long_options: Vec<LongOption>,
    /// C `optind`; `argv[0]` is the program name and is never parsed.
    optind: usize,
    /// C `place`: byte offset inside `argv[optind]` when scanning a bundle, else `None`.
    place: Option<usize>,
    /// Non-option arguments in their original relative order (after permutation).
    pub(crate) nonopts: Vec<String>,
    /// Diagnostics the C parser writes to stderr, without the program-name prefix.
    pub(crate) diagnostics: String,
}

impl<'a> Getopt<'a> {
    pub(crate) fn new(
        argv: &'a [&'a str],
        options: Vec<u8>,
        long_options: Vec<LongOption>,
    ) -> Self {
        Self {
            argv,
            options,
            long_options,
            optind: 1,
            place: None,
            nonopts: Vec::new(),
            diagnostics: String::new(),
        }
    }

    fn warn(&mut self, message: String) {
        self.diagnostics.push_str(&message);
        self.diagnostics.push('\n');
    }

    /// The next option, or `None` at the end of the argument vector.
    pub(crate) fn next(&mut self) -> Option<Opt> {
        loop {
            if self.place.is_none() {
                if self.optind >= self.argv.len() {
                    return None;
                }
                let arg = self.argv[self.optind];
                let bytes = arg.as_bytes();
                if bytes.first() != Some(&b'-') || bytes == b"-" {
                    self.nonopts.push(arg.to_owned());
                    self.optind += 1;
                    continue;
                }
                if bytes == b"--" {
                    self.optind += 1;
                    self.nonopts
                        .extend(self.argv[self.optind..].iter().map(|arg| (*arg).to_owned()));
                    self.optind = self.argv.len();
                    return None;
                }
                self.place = Some(1);
            }

            let arg = self.argv[self.optind];
            let bytes = arg.as_bytes();
            let offset = self.place.expect("scanner has a position");
            if offset != 0 && bytes.get(offset) == Some(&b'-') {
                // `--name`: parse_long_options advances optind before matching and clears the
                // scanning position afterwards.
                self.place = None;
                self.optind += 1;
                return Some(self.parse_long(arg, offset + 1));
            }

            let code = bytes[offset];
            let next = offset + 1;
            if code == b':' || !self.options.contains(&code) {
                if next >= bytes.len() {
                    self.place = None;
                    self.optind += 1;
                } else {
                    self.place = Some(next);
                }
                self.warn(format!("unknown option -- {}", char::from(code)));
                return Some(Opt::Short {
                    code: b'?',
                    arg: None,
                });
            }

            let index = self
                .options
                .iter()
                .position(|&option| option == code)
                .expect("option character is listed");
            if code == b'W' && self.options.get(index + 1) == Some(&b';') {
                // `-W long-option`: the rest of the bundle (or the next argument) is a long
                // option name.
                if next < bytes.len() {
                    self.optind += 1;
                    self.place = None;
                    return Some(self.parse_long(arg, next));
                }
                if self.optind + 1 >= self.argv.len() {
                    self.optind += 1;
                    self.place = None;
                    self.warn("option requires an argument -- W".to_owned());
                    return Some(Opt::Short {
                        code: b'?',
                        arg: None,
                    });
                }
                self.optind += 2;
                self.place = None;
                return Some(self.parse_long(self.argv[self.optind - 1], 0));
            }

            if self.options.get(index + 1) != Some(&b':') {
                if next >= bytes.len() {
                    self.place = None;
                    self.optind += 1;
                } else {
                    self.place = Some(next);
                }
                return Some(Opt::Short { code, arg: None });
            }

            let optional = self.options.get(index + 2) == Some(&b':');
            if next < bytes.len() {
                let value = arg[next..].to_owned();
                self.place = None;
                self.optind += 1;
                return Some(Opt::Short {
                    code,
                    arg: Some(value),
                });
            }
            if optional {
                self.place = None;
                self.optind += 1;
                return Some(Opt::Short { code, arg: None });
            }
            if self.optind + 1 >= self.argv.len() {
                self.place = None;
                self.optind += 1;
                self.warn(format!(
                    "option requires an argument -- {}",
                    char::from(code)
                ));
                return Some(Opt::Short {
                    code: b'?',
                    arg: None,
                });
            }
            let value = self.argv[self.optind + 1].to_owned();
            self.place = None;
            self.optind += 2;
            return Some(Opt::Short {
                code,
                arg: Some(value),
            });
        }
    }

    fn parse_long(&mut self, arg: &str, name_start: usize) -> Opt {
        let rest = &arg[name_start..];
        let (name, equal) = match rest.find('=') {
            Some(index) => (&rest[..index], Some(rest[index + 1..].to_owned())),
            None => (rest, None),
        };

        let mut matched = None;
        let mut ambiguous = false;
        for (index, option) in self.long_options.iter().enumerate() {
            if !option.name.as_bytes().starts_with(name.as_bytes()) {
                continue;
            }
            if option.name.len() == name.len() {
                matched = Some(index);
                ambiguous = false;
                break;
            }
            match matched {
                None => matched = Some(index),
                Some(previous) => {
                    let previous = &self.long_options[previous];
                    if previous.has_arg != option.has_arg || previous.val != option.val {
                        ambiguous = true;
                    }
                }
            }
        }

        if ambiguous {
            self.warn(format!("ambiguous option -- {name}"));
            return Opt::Short {
                code: b'?',
                arg: None,
            };
        }
        let Some(index) = matched else {
            self.warn(format!("unknown option -- {rest}"));
            return Opt::Short {
                code: b'?',
                arg: None,
            };
        };

        let option = self.long_options[index].clone();
        if !option.has_arg && equal.is_some() {
            self.warn(format!("option doesn't take an argument -- {name}"));
            return Opt::Short {
                code: b'?',
                arg: None,
            };
        }
        let mut value = None;
        if option.has_arg {
            if let Some(equal) = equal {
                value = Some(equal);
            } else if self.optind < self.argv.len() {
                value = Some(self.argv[self.optind].to_owned());
                self.optind += 1;
            } else {
                self.warn(format!("option requires an argument -- {name}"));
                return Opt::Short {
                    code: b'?',
                    arg: None,
                };
            }
        }
        Opt::Long {
            name: option.name,
            code: option.val,
            arg: value,
        }
    }
}
