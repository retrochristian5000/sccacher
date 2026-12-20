// Copyright 2016 Mozilla Foundation
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::compiler::args::*;
use crate::compiler::c::{ArtifactDescriptor, CCompilerImpl, CCompilerKind, ParsedArguments};
use crate::compiler::{
    CCompileCommand, Cacheable, ColorMode, CompileCommand, CompilerArguments, Language,
    clang,
};
use crate::compiler::warnings::{self, WarningOption};
use crate::mock_command::CommandCreatorSync;
use crate::util::OsStrExt;
use crate::{counted_array, dist};
use async_trait::async_trait;
use fs::File;
use fs_err as fs;
use std::collections::HashMap;
use std::env;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process;

use crate::errors::*;

mod commands;
pub use commands::{generate_compile_commands, preprocess};

/// A struct on which to implement `CCompilerImpl`.
#[derive(Clone, Debug)]
pub struct Gcc {
    pub gplusplus: bool,
    pub version: Option<String>,
    pub assembler_digest: Option<String>,
}

#[async_trait]
impl CCompilerImpl for Gcc {
    fn kind(&self) -> CCompilerKind {
        CCompilerKind::Gcc
    }
    fn plusplus(&self) -> bool {
        self.gplusplus
    }
    fn version(&self) -> Option<String> {
        self.version.clone()
    }
    fn assembler_digest(&self) -> Option<String> {
        self.assembler_digest.clone()
    }
    fn parse_arguments(
        &self,
        arguments: &[OsString],
        cwd: &Path,
        _env_vars: &[(OsString, OsString)],
    ) -> CompilerArguments<ParsedArguments> {
        parse_arguments(arguments, cwd, &ARGS[..], self.gplusplus, self.kind())
    }

    #[allow(clippy::too_many_arguments)]
    async fn preprocess<T>(
        &self,
        creator: &T,
        executable: &Path,
        parsed_args: &ParsedArguments,
        cwd: &Path,
        env_vars: &[(OsString, OsString)],
        may_dist: bool,
        rewrite_includes_only: bool,
        preprocessor_cache_mode: bool,
    ) -> Result<process::Output>
    where
        T: CommandCreatorSync,
    {
        let ignorable_whitespace_flags = if preprocessor_cache_mode {
            vec![]
        } else {
            vec!["-P".to_string()]
        };
        preprocess(
            creator,
            executable,
            parsed_args,
            cwd,
            env_vars,
            may_dist,
            self.kind(),
            rewrite_includes_only,
            ignorable_whitespace_flags,
            language_to_gcc_arg,
        )
        .await
    }

    fn generate_compile_commands<T>(
        &self,
        path_transformer: &mut dist::PathTransformer,
        executable: &Path,
        parsed_args: &ParsedArguments,
        cwd: &Path,
        env_vars: &[(OsString, OsString)],
        rewrite_includes_only: bool,
    ) -> Result<(
        Box<dyn CompileCommand<T>>,
        Option<dist::CompileCommand>,
        Cacheable,
    )>
    where
        T: CommandCreatorSync,
    {
        generate_compile_commands(
            path_transformer,
            executable,
            parsed_args,
            cwd,
            env_vars,
            self.kind(),
            rewrite_includes_only,
            language_to_gcc_arg,
        )
        .map(|(command, dist_command, cacheable)| {
            (CCompileCommand::new(command), dist_command, cacheable)
        })
    }
}

ArgData! { pub
    TooHardFlag,
    TooHard(OsString),
    DiagnosticsColor(OsString),
    DiagnosticsColorFlag,
    NoDiagnosticsColorFlag,
    // Should only be necessary for -Xclang flags - unknown flags not hidden behind
    // that are assumed to not affect compilation
    PassThroughFlag,
    PassThrough(OsString),
    PassThroughPath(PathBuf),
    PreprocessorArgumentFlag,
    PreprocessorArgument(OsString),
    PreprocessorArgumentPath(PathBuf),
    // Precompiled inputs must affect both preprocessing and the object cache key.
    PreprocessorArgumentExtraHashFile(PathBuf),
    // Used for arguments that shouldn't affect the computed hash
    UnhashedFlag,
    Unhashed(OsString),
    DoCompilation,
    Output(PathBuf),
    NeedDepTarget,
    // Though you might think this should be a path as it's a Makefile target,
    // it's not treated as a path by the compiler - it's just written wholesale
    // (including any funny make syntax) into the dep file.
    DepTarget(OsString),
    DepArgumentPath(PathBuf),
    Language(OsString),
    SplitDwarf,
    ProfileGenerate,
    ProfileGenerateWithPath(OsString),
    ClangProfileUse(PathBuf),
    TestCoverage,
    Coverage,
    ModuleOnlyFlag,
    ExtraHashFile(PathBuf),
    // Only valid for clang, but this needs to be here since clang shares gcc's arg parsing.
    // For -fmodule-file which can be either "path" or "name=path"
    ExtraHashFileClangModuleFile(OsString),
    // For -fmodule-output
    ClangModuleOutput(OsString),
    XClang(OsString),
    Arch(OsString),
    PedanticFlag,
    Standard(OsString),
    SerializeDiagnostics(PathBuf),
    // Only valid for clang, but this needs to be here since clang shares gcc's
    // arg parsing.
    IntegratedAs,
    NoIntegratedAs,
}

use self::ArgData::*;

pub(crate) const ARCH_FLAG: &str = "-arch";

// Mostly taken from https://github.com/ccache/ccache/blob/master/src/ccache/compopt.cpp#L52-L183
counted_array!(pub static ARGS: [ArgInfo<ArgData>; _] = [
    flag!("-", TooHardFlag),
    flag!("--coverage", Coverage),
    take_arg!("--param", OsString, Separated, PassThrough),
    flag!("--save-temps", TooHardFlag),
    flag!("--save-temps=cwd", TooHardFlag),
    flag!("--save-temps=obj", TooHardFlag),
    take_arg!("--serialize-diagnostics", PathBuf, Separated, SerializeDiagnostics),
    take_arg!("--sysroot", PathBuf, Separated, PassThroughPath),
    take_arg!("-A", OsString, Separated, PassThrough),
    take_arg!("-B", PathBuf, CanBeSeparated, PassThroughPath),
    take_arg!("-D", OsString, CanBeSeparated, PassThrough),
    flag!("-E", TooHardFlag),
    take_arg!("-F", PathBuf, CanBeSeparated, PreprocessorArgumentPath),
    take_arg!("-G", OsString, Separated, PassThrough),
    take_arg!("-I", PathBuf, CanBeSeparated, PreprocessorArgumentPath),
    take_arg!("-L", OsString, Separated, PassThrough),
    flag!("-M", TooHardFlag),
    flag!("-MD", NeedDepTarget),
    take_arg!("-MF", PathBuf, Separated, DepArgumentPath),
    flag!("-MM", TooHardFlag),
    flag!("-MMD", NeedDepTarget),
    flag!("-MP", NeedDepTarget),
    take_arg!("-MQ", OsString, Separated, DepTarget),
    take_arg!("-MT", OsString, Separated, DepTarget),
    flag!("-P", TooHardFlag),
    take_arg!("-U", OsString, CanBeSeparated, PassThrough),
    take_arg!("-V", OsString, Separated, PassThrough),
    flag!("-Werror=pedantic", PedanticFlag),
    take_arg!("-Wp", OsString, Concatenated(b','), PreprocessorArgument),
    flag!("-Wpedantic", PedanticFlag),
    take_arg!("-Xassembler", OsString, Separated, PassThrough),
    take_arg!("-Xlinker", OsString, Separated, PassThrough),
    take_arg!("-Xpreprocessor", OsString, Separated, PreprocessorArgument),
    take_arg!(ARCH_FLAG, OsString, Separated, Arch),
    take_arg!("-aux-info", OsString, Separated, PassThrough),
    take_arg!("-b", OsString, Separated, PassThrough),
    flag!("-c", DoCompilation),
    take_arg!("-fcallgraph-info", OsString, Concatenated(b'='), TooHard),
    take_arg!("-fdiagnostics-color", OsString, Concatenated(b'='), DiagnosticsColor),
    // Old: gcc/clang header module flag.
    flag!("-fmodules", TooHardFlag),
    // New: C++20 gcc modules flag.
    // TODO: Add support for GCC modules
    // See https://github.com/mozilla/sccache/issues/2630
    flag!("-fmodules-ts", TooHardFlag),
    flag!("-fno-diagnostics-color", NoDiagnosticsColorFlag),
    flag!("-fno-profile-generate", TooHardFlag),
    flag!("-fno-profile-use", TooHardFlag),
    flag!("-fno-working-directory", PreprocessorArgumentFlag),
    take_arg!("-fplugin", OsString, Concatenated(b'='), TooHard),
    flag!("-fprofile-arcs", ProfileGenerate),
    flag!("-fprofile-generate", ProfileGenerate),
    // Explicit profile directories need the same profiling treatment as the
    // bare flag. Bypass the cache until that joined form is supported.
    take_arg!("-fprofile-generate=", OsString, Concatenated, TooHard),
    take_arg!("-fprofile-use", OsString, Concatenated, TooHard),
    flag!("-frepo", TooHardFlag),
    flag!("-fstack-usage", TooHardFlag),
    flag!("-fsyntax-only", TooHardFlag),
    flag!("-ftest-coverage", TestCoverage),
    flag!("-fworking-directory", PreprocessorArgumentFlag),
    flag!("-gsplit-dwarf", SplitDwarf),
    take_arg!("-idirafter", PathBuf, CanBeSeparated, PreprocessorArgumentPath),
    take_arg!("-iframework", PathBuf, CanBeSeparated, PreprocessorArgumentPath),
    take_arg!("-imacros", PathBuf, CanBeSeparated, PreprocessorArgumentPath),
    take_arg!("-imultilib", PathBuf, CanBeSeparated, PreprocessorArgumentPath),
    take_arg!("-include", PathBuf, CanBeSeparated, PreprocessorArgumentPath),
    take_arg!("-index-store-path", OsString, Separated, TooHard),
    take_arg!("-install_name", OsString, Separated, PassThrough),
    take_arg!("-iprefix", PathBuf, CanBeSeparated, PreprocessorArgumentPath),
    take_arg!("-iquote", PathBuf, CanBeSeparated, PreprocessorArgumentPath),
    take_arg!("-isysroot", PathBuf, CanBeSeparated, PreprocessorArgumentPath),
    take_arg!("-isystem", PathBuf, CanBeSeparated, PreprocessorArgumentPath),
    take_arg!("-ivfsstatcache", PathBuf, CanBeSeparated, PassThroughPath),
    take_arg!("-iwithprefix", PathBuf, CanBeSeparated, PreprocessorArgumentPath),
    take_arg!("-iwithprefixbefore", PathBuf, CanBeSeparated, PreprocessorArgumentPath),
    flag!("-nostdinc", PreprocessorArgumentFlag),
    flag!("-nostdinc++", PreprocessorArgumentFlag),
    take_arg!("-o", PathBuf, CanBeSeparated, Output),
    flag!("-pedantic", PedanticFlag),
    flag!("-pedantic-errors", PedanticFlag),
    flag!("-pipe", UnhashedFlag),
    flag!("-remap", PreprocessorArgumentFlag),
    flag!("-save-temps", TooHardFlag),
    flag!("-save-temps=cwd", TooHardFlag),
    flag!("-save-temps=obj", TooHardFlag),
    take_arg!("-std", OsString, Concatenated(b'='), Standard),
    take_arg!("-stdlib", OsString, Concatenated(b'='), PreprocessorArgument),
    flag!("-trigraphs", PreprocessorArgumentFlag),
    take_arg!("-u", OsString, CanBeSeparated, PassThrough),
    take_arg!("-x", OsString, CanBeSeparated, Language),
    take_arg!("-z", OsString, CanBeSeparated, PassThrough),
    take_arg!("@", OsString, Concatenated, TooHard),
]);

/// Parse `arguments`, determining whether it is supported.
///
/// If any of the entries in `arguments` result in a compilation that
/// cannot be cached, return `CompilerArguments::CannotCache`.
/// If the commandline described by `arguments` is not compilation,
/// return `CompilerArguments::NotCompilation`.
/// Otherwise, return `CompilerArguments::Ok(ParsedArguments)`, with
/// the `ParsedArguments` struct containing information parsed from
/// `arguments`.
pub fn parse_arguments<S>(
    arguments: &[OsString],
    cwd: &Path,
    arg_info: S,
    plusplus: bool,
    kind: CCompilerKind,
) -> CompilerArguments<ParsedArguments>
where
    S: SearchableArgInfo<ArgData>,
{
    let mut output_arg = None;
    let mut module_output_path = None;
    let mut module_only_flag = false;
    let mut input_arg = None;
    let mut double_dash_input = false;
    let mut dep_target = None;
    let mut dep_flag = OsString::from("-MT");
    let mut common_args = vec![];
    let mut arch_args = vec![];
    let mut unhashed_args = vec![];
    let mut preprocessor_args = vec![];
    let mut dependency_args = vec![];
    let mut extra_hash_files = vec![];
    let mut compilation = false;
    let mut multiple_input = false;
    let mut multiple_input_files = Vec::new();
    let mut pedantic_flag = false;
    let mut language_extensions = true; // by default, GCC allows extensions
    let mut split_dwarf = false;
    let mut need_explicit_dep_target = false;
    let mut dep_path = None;
    enum DepArgumentRequirePath {
        NotNeeded,
        Missing,
        Provided,
    }
    let mut need_explicit_dep_argument_path = DepArgumentRequirePath::NotNeeded;
    let mut language = None;
    // Clang assembles in-process unless told otherwise; the other compilers
    // parsed here always hand off to a separate assembler.
    let mut integrated_assembler = kind == CCompilerKind::Clang;
    let mut compilation_flag = OsString::new();
    let mut profile_generate = false;
    let mut outputs_gcno = false;
    let mut xclangs: Vec<OsString> = vec![];
    let mut color_mode = ColorMode::Auto;
    let mut seen_arch = None;
    let mut serialize_diagnostics = None;
    let dont_cache_multiarch = env::var("SCCACHE_CACHE_MULTIARCH").is_err();

    // Custom iterator to expand `@` arguments which stand for reading a file
    // and interpreting it as a list of more arguments.
    let it = ExpandIncludeFile::new(cwd, arguments);

    let mut too_hard_for_preprocessor_cache_mode = None;

    let mut args_iter = ArgsIter::new(it, arg_info);
    if kind == CCompilerKind::Clang {
        args_iter = args_iter.with_double_dashes();
    }
    for arg in args_iter {
        let arg = try_or_cannot_cache!(arg, "argument parse");
        // Check if the value part of this argument begins with '@'. If so, we either
        // failed to expand it, or it was a concatenated argument - either way, bail.
        // We refuse to cache concatenated arguments (like "-include@foo") because they're a
        // mess. See https://github.com/mozilla/sccache/issues/150#issuecomment-318586953
        match arg {
            Argument::WithValue(_, ref v, ArgDisposition::Separated)
            | Argument::WithValue(_, ref v, ArgDisposition::CanBeConcatenated(_))
            | Argument::WithValue(_, ref v, ArgDisposition::CanBeSeparated(_)) => {
                if v.clone().into_arg_os_string().starts_with("@") {
                    cannot_cache!("@");
                }
            }
            // Empirically, concatenated arguments appear not to interpret '@' as
            // an include directive, so just continue.
            Argument::WithValue(_, _, ArgDisposition::Concatenated(_))
            | Argument::Raw(_)
            | Argument::UnknownFlag(_)
            | Argument::Flag(_, _) => {}
        }

        // Forwarded diagnostic controls may produce different stderr without
        // changing preprocessed bytes. They also cross argument groups when
        // we reconstruct the command. Until both properties are accounted for,
        // let the original driver invocation handle them without caching.
        match arg.get_data() {
            Some(PreprocessorArgument(value)) if arg.flag_str() == Some("-Wp") => {
                if value
                    .as_encoded_bytes()
                    .split(|&byte| byte == b',')
                    .any(|part| warnings::classify_bytes(part).is_some())
                {
                    cannot_cache!("forwarded warning options");
                }
            }
            Some(PreprocessorArgument(value)) if arg.flag_str() == Some("-Xpreprocessor") => {
                if warnings::classify(value).is_some() {
                    cannot_cache!("forwarded warning options");
                }
            }
            Some(XClang(value)) if warnings::classify(value).is_some() => {
                cannot_cache!("forwarded warning options");
            }
            _ => {}
        }

        // Match diagnostic families rather than maintain a list of compiler
        // warning names. Keep the original OsString and its position among
        // common arguments. Known special cases (e.g. GCC pedantic handling)
        // continue through the existing argument table.
        if let Argument::UnknownFlag(ref flag) = arg
            && warnings::classify(flag).is_some_and(|option| option != WarningOption::ToolForwarding)
        {
            common_args.push(flag.clone());
            continue;
        }

        match arg.get_data() {
            Some(TooHardFlag) | Some(TooHard(_)) => {
                cannot_cache!(arg.flag_str().expect("Can't be Argument::Raw/UnknownFlag",))
            }
            Some(ModuleOnlyFlag) => module_only_flag = true,
            Some(PedanticFlag) => pedantic_flag = true,
            // standard values vary, but extension values all start with "gnu"
            Some(Standard(version)) => language_extensions = version.starts_with("gnu"),
            Some(SplitDwarf) => split_dwarf = true,
            Some(DoCompilation) => {
                compilation = true;
                compilation_flag =
                    OsString::from(arg.flag_str().expect("Compilation flag expected"));
            }
            Some(ProfileGenerate) | Some(ProfileGenerateWithPath(_)) => profile_generate = true,
            Some(ClangProfileUse(path)) => {
                extra_hash_files.push(clang::resolve_profile_use_path(path, cwd));
            }
            Some(TestCoverage) => outputs_gcno = true,
            Some(Coverage) => {
                outputs_gcno = true;
                profile_generate = true;
            }
            Some(IntegratedAs) => integrated_assembler = true,
            Some(NoIntegratedAs) => integrated_assembler = false,
            Some(DiagnosticsColorFlag) => color_mode = ColorMode::On,
            Some(NoDiagnosticsColorFlag) => color_mode = ColorMode::Off,
            Some(DiagnosticsColor(value)) => {
                color_mode = match value.to_str().unwrap_or("auto") {
                    "" | "always" => ColorMode::On,
                    "never" => ColorMode::Off,
                    _ => ColorMode::Auto,
                };
            }
            Some(Output(p)) => output_arg = Some(p.clone()),
            Some(ClangModuleOutput(p)) => {
                if let Some(p) = p.split_prefix("=") {
                    module_output_path = Some(Some(PathBuf::from(p)));
                } else if p.is_empty() {
                    module_output_path = Some(None);
                } else {
                    cannot_cache!(
                        "unknown module output format",
                        p.to_string_lossy().into_owned()
                    );
                }
            }
            Some(NeedDepTarget) => {
                need_explicit_dep_target = true;
                if let DepArgumentRequirePath::NotNeeded = need_explicit_dep_argument_path {
                    need_explicit_dep_argument_path = DepArgumentRequirePath::Missing;
                }
            }
            Some(DepTarget(s)) => {
                dep_flag = OsString::from(arg.flag_str().expect("Dep target flag expected"));
                dep_target = Some(s.clone());
            }
            Some(DepArgumentPath(path)) => {
                need_explicit_dep_argument_path = DepArgumentRequirePath::Provided;
                dep_path = Some(path.clone());
            }
            Some(SerializeDiagnostics(path)) => {
                serialize_diagnostics = Some(path.clone());
            }
            Some(ExtraHashFile(_))
            | Some(ExtraHashFileClangModuleFile(_))
            | Some(PassThroughFlag)
            | Some(PreprocessorArgumentFlag)
            | Some(PreprocessorArgument(_))
            | Some(PreprocessorArgumentPath(_))
            | Some(PreprocessorArgumentExtraHashFile(_))
            | Some(PassThrough(_))
            | Some(PassThroughPath(_))
            | Some(UnhashedFlag)
            | Some(Unhashed(_)) => {}
            Some(Language(lang)) => {
                language = match lang.to_string_lossy().as_ref() {
                    // From https://gcc.gnu.org/onlinedocs/gcc/Overall-Options.html
                    // and https://github.com/llvm/llvm-project/blob/main/clang/include/clang/Driver/Types.def
                    "assembler" => Some(Language::Assembler),
                    "assembler-with-cpp" => Some(Language::AssemblerToPreprocess),
                    "c" => Some(Language::C),
                    "c-header" => Some(Language::CHeader),
                    "c++" => Some(Language::Cxx),
                    "c++-header" => Some(Language::CxxHeader),
                    "c++-module" => Some(Language::CxxModule),
                    "objective-c" => Some(Language::ObjectiveC),
                    "objective-c-header" => Some(Language::ObjectiveCHeader),
                    "objective-c++" => Some(Language::ObjectiveCxx),
                    "objective-c++-header" => Some(Language::ObjectiveCxxHeader),
                    "cu" => Some(Language::Cuda),
                    "rs" => Some(Language::Rust),
                    "cuda" => Some(Language::Cuda),
                    "hip" => Some(Language::Hip),
                    _ => cannot_cache!("-x"),
                };
            }
            Some(Arch(arch)) => {
                match seen_arch {
                    Some(s) if &s != arch && dont_cache_multiarch => {
                        cannot_cache!(
                            "multiple different -arch, and SCCACHE_CACHE_MULTIARCH not set"
                        )
                    }
                    _ => {}
                }
                seen_arch = Some(arch.clone());
            }
            Some(XClang(s)) => xclangs.push(s.clone()),
            None => match arg {
                Argument::Raw(ref val) if val == "--" => {
                    if input_arg.is_none() {
                        double_dash_input = true;
                    }
                }
                Argument::Raw(ref val) => {
                    if input_arg.is_some() {
                        multiple_input = true;
                        multiple_input_files.push(val.clone());
                    }
                    input_arg = Some(val.clone());
                }
                Argument::UnknownFlag(_) => {}
                _ => unreachable!(),
            },
        }
        let args = match arg.get_data() {
            Some(SplitDwarf)
            | Some(ModuleOnlyFlag)
            | Some(PedanticFlag)
            | Some(Standard(_))
            | Some(ProfileGenerate)
            | Some(ProfileGenerateWithPath(_))
            | Some(ClangProfileUse(_))
            | Some(TestCoverage)
            | Some(Coverage)
            | Some(DiagnosticsColor(_))
            | Some(DiagnosticsColorFlag)
            | Some(NoDiagnosticsColorFlag)
            | Some(PassThroughFlag)
            | Some(PassThrough(_))
            | Some(ClangModuleOutput(_))
            | Some(IntegratedAs)
            | Some(NoIntegratedAs)
            | Some(PassThroughPath(_)) => &mut common_args,
            Some(UnhashedFlag) | Some(Unhashed(_)) => &mut unhashed_args,
            Some(Arch(_)) => &mut arch_args,
            Some(ExtraHashFile(path)) => {
                extra_hash_files.push(cwd.join(path));
                &mut common_args
            }
            Some(ExtraHashFileClangModuleFile(val)) => {
                // -fmodule-file can be either "path" or "name=path"
                let val_str = val.to_string_lossy();
                let path = if let Some(idx) = val_str.find('=') {
                    PathBuf::from(&val_str[idx + 1..])
                } else {
                    PathBuf::from(val)
                };
                extra_hash_files.push(cwd.join(path));
                &mut common_args
            }
            Some(PreprocessorArgument(_)) => {
                if matches!(arg.flag_str(), Some("-Xpreprocessor" | "-Wp")) {
                    too_hard_for_preprocessor_cache_mode = Some(arg.to_os_string());
                }
                &mut preprocessor_args
            }
            Some(PreprocessorArgumentFlag) | Some(PreprocessorArgumentPath(_)) => {
                &mut preprocessor_args
            }
            Some(PreprocessorArgumentExtraHashFile(path)) => {
                // Clang's -E output can omit declarations and macro state loaded
                // from a PCH; hash the binary regardless of preprocessor output.
                extra_hash_files.push(cwd.join(path));
                &mut preprocessor_args
            }
            Some(DepArgumentPath(_)) | Some(NeedDepTarget) => &mut dependency_args,
            Some(DoCompilation)
            | Some(Language(_))
            | Some(Output(_))
            | Some(XClang(_))
            | Some(DepTarget(_))
            | Some(SerializeDiagnostics(_)) => continue,
            Some(TooHardFlag) | Some(TooHard(_)) => unreachable!(),
            None => match arg {
                Argument::Raw(_) => continue,
                Argument::UnknownFlag(_) => &mut common_args,
                _ => unreachable!(),
            },
        };

        // Normalize attributes such as "-I foo", "-D FOO=bar", as
        // "-Ifoo", "-DFOO=bar", etc. and "-includefoo", "idirafterbar" as
        // "-include foo", "-idirafter bar", etc.
        let norm = match arg.flag_str() {
            Some(s) if s.len() == 2 => NormalizedDisposition::Concatenated,
            _ => NormalizedDisposition::Separated,
        };

        match arg.get_data() {
            Some(DiagnosticsColor(_)) | Some(DiagnosticsColorFlag) => {}
            _ => args.extend(arg.normalize(norm).iter_os_strings()),
        }
    }

    let xclang_it = ExpandIncludeFile::new(cwd, &xclangs);
    let mut follows_plugin_arg = false;
    for arg in ArgsIter::new(xclang_it, (&ARGS[..], &clang::ARGS[..])) {
        let arg = try_or_cannot_cache!(arg, "argument parse");
        let args = match arg.get_data() {
            Some(SplitDwarf)
            | Some(ModuleOnlyFlag)
            | Some(PedanticFlag)
            | Some(Standard(_))
            | Some(ProfileGenerate)
            | Some(ProfileGenerateWithPath(_))
            | Some(ClangProfileUse(_))
            | Some(TestCoverage)
            | Some(Coverage)
            | Some(DoCompilation)
            | Some(Language(_))
            | Some(Output(_))
            | Some(ClangModuleOutput(_))
            | Some(TooHardFlag)
            | Some(XClang(_))
            | Some(IntegratedAs)
            | Some(NoIntegratedAs)
            | Some(TooHard(_)) => cannot_cache!(
                arg.flag_str()
                    .unwrap_or("Can't handle complex arguments through clang",)
            ),
            None => match arg {
                Argument::Raw(_) if follows_plugin_arg => &mut common_args,
                Argument::Raw(flag) => cannot_cache!(
                    "Can't handle Raw arguments with -Xclang",
                    flag.to_str().unwrap_or("").to_string()
                ),
                Argument::UnknownFlag(flag) => {
                    cannot_cache!(
                        "Can't handle UnknownFlag arguments with -Xclang",
                        flag.to_str().unwrap_or("").to_string()
                    )
                }
                _ => unreachable!(),
            },
            Some(DiagnosticsColor(_))
            | Some(DiagnosticsColorFlag)
            | Some(NoDiagnosticsColorFlag)
            | Some(Arch(_))
            | Some(PassThrough(_))
            | Some(PassThroughFlag)
            | Some(PassThroughPath(_))
            | Some(SerializeDiagnostics(_)) => &mut common_args,
            Some(UnhashedFlag) | Some(Unhashed(_)) => &mut unhashed_args,
            Some(ExtraHashFile(path)) => {
                extra_hash_files.push(cwd.join(path));
                &mut common_args
            }
            Some(ExtraHashFileClangModuleFile(val)) => {
                // -fmodule-file can be either "path" or "name=path"
                let val_str = val.to_string_lossy();
                let path = if let Some(idx) = val_str.find('=') {
                    PathBuf::from(&val_str[idx + 1..])
                } else {
                    PathBuf::from(val)
                };
                extra_hash_files.push(cwd.join(path));
                &mut common_args
            }
            Some(PreprocessorArgumentFlag)
            | Some(PreprocessorArgument(_))
            | Some(PreprocessorArgumentPath(_)) => &mut preprocessor_args,
            Some(PreprocessorArgumentExtraHashFile(path)) => {
                // -Xclang -include-pch -Xclang <path> is CMake's PCH consumer.
                extra_hash_files.push(cwd.join(path));
                &mut preprocessor_args
            }
            Some(DepTarget(_)) | Some(DepArgumentPath(_)) | Some(NeedDepTarget) => {
                &mut dependency_args
            }
        };
        follows_plugin_arg = match arg.flag_str() {
            Some(s) => s == "-plugin-arg",
            _ => false,
        };

        // Normalize attributes such as "-I foo", "-D FOO=bar", as
        // "-Ifoo", "-DFOO=bar", etc. and "-includefoo", "idirafterbar" as
        // "-include foo", "-idirafter bar", etc.
        let norm = match arg.flag_str() {
            Some(s) if s.len() == 2 => NormalizedDisposition::Concatenated,
            _ => NormalizedDisposition::Separated,
        };
        for arg in arg.normalize(norm).iter_os_strings() {
            args.push("-Xclang".into());
            args.push(arg);
        }
    }

    // We only support compilation.
    if !compilation {
        return CompilerArguments::NotCompilation;
    }
    // Can't cache compilations with multiple inputs.
    if multiple_input {
        cannot_cache!(
            "multiple input files",
            format!("{:?}", multiple_input_files)
        );
    }
    let input = match input_arg {
        Some(i) => i,
        // We can't cache compilation without an input.
        None => cannot_cache!("no input file"),
    };
    let language = match language {
        None => {
            let mut lang = Language::from_file_name(Path::new(&input));
            if let (Some(Language::C), true) = (lang, plusplus) {
                lang = Some(Language::Cxx);
            }
            lang
        }
        l => l,
    };
    let language = match language {
        Some(l) => l,
        None => cannot_cache!("unknown source language"),
    };
    // Clang also generates PCH by compiling a header language directly,
    // without spelling -emit-pch. Such outputs contain serialized macro/AST
    // state that the ordinary -E output does not describe.
    if kind == CCompilerKind::Clang
        && matches!(
            language,
            Language::CHeader
                | Language::CxxHeader
                | Language::ObjectiveCHeader
                | Language::ObjectiveCxxHeader
        )
    {
        cannot_cache!("clang precompiled header");
    }
    let mut outputs = HashMap::new();
    let output = match output_arg {
        // We can't cache compilation that doesn't go to a file
        None => PathBuf::from(Path::new(&input).with_extension("o").file_name().unwrap()),
        Some(o) => o,
    };
    if split_dwarf {
        let dwo = output.with_extension("dwo");
        common_args.push(OsString::from(
            "-D_gsplit_dwarf_path=".to_owned() + dwo.to_str().unwrap(),
        ));
        // -gsplit-dwarf doesn't guarantee .dwo file if no -g is specified
        outputs.insert(
            "dwo",
            ArtifactDescriptor {
                path: dwo,
                optional: true,
            },
        );
    }
    let suppress_rewrite_includes_only = match kind {
        CCompilerKind::Gcc => language_extensions && pedantic_flag,
        _ => false,
    };
    if outputs_gcno {
        let gcno = output.with_extension("gcno");
        outputs.insert(
            "gcno",
            ArtifactDescriptor {
                path: gcno,
                optional: false,
            },
        );
        profile_generate = true;
    }

    // If the language doesn't need preprocessing, it doesn't generate a dependency file. See issue #2664
    if language.needs_c_preprocessing() {
        if need_explicit_dep_target {
            dependency_args.push(dep_flag);
            dependency_args.push(dep_target.unwrap_or_else(|| output.clone().into_os_string()));
        }
        if let DepArgumentRequirePath::Missing = need_explicit_dep_argument_path {
            dependency_args.push(OsString::from("-MF"));
            dependency_args.push(Path::new(&output).with_extension("d").into_os_string());
        }

        if let Some(path) = dep_path {
            outputs.insert(
                "d",
                ArtifactDescriptor {
                    path: path.clone(),
                    optional: false,
                },
            );
        }
    }

    if let Some(path) = serialize_diagnostics {
        outputs.insert(
            "dia",
            ArtifactDescriptor {
                path: path.clone(),
                optional: false,
            },
        );
    }

    if !module_only_flag {
        outputs.extend(module_output_path.into_iter().map(|p| {
            (
                "module",
                module_artifact_descriptor(Path::new(&input), &output, p.as_deref()),
            )
        }));
    }

    // Sometimes if this is precompiled this will be a module file,
    // however we call it an object because there MUST be an object file output.
    outputs.insert(
        "obj",
        ArtifactDescriptor {
            path: output,
            optional: false,
        },
    );

    CompilerArguments::Ok(ParsedArguments {
        input: input.into(),
        double_dash_input,
        language,
        compilation_flag,
        depfile: None,
        outputs,
        dependency_args,
        preprocessor_args,
        common_args,
        arch_args,
        unhashed_args,
        extra_dist_files: vec![],
        extra_hash_files,
        uses_external_assembler: !integrated_assembler,
        msvc_show_includes: false,
        profile_generate,
        color_mode,
        suppress_rewrite_includes_only,
        too_hard_for_preprocessor_cache_mode,
    })
}

fn module_artifact_descriptor(
    input: &Path,
    output: &Path,
    module_output_path: Option<&Path>,
) -> ArtifactDescriptor {
    let empty_os_string = OsString::new();

    let path = module_output_path
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| {
            let input_file_name = input.file_name().unwrap_or(&empty_os_string);
            let mut path = output.with_file_name(input_file_name);
            let mut ext = path
                .extension()
                .map(|e| e.to_os_string())
                .unwrap_or_default();
            ext.push(".pcm");
            path.set_extension(ext);
            path
        });

    ArtifactDescriptor {
        path,
        optional: false,
    }
}

pub fn language_to_gcc_arg(lang: Language) -> Option<&'static str> {
    lang.to_gcc_arg()
}

pub struct ExpandIncludeFile<'a> {
    cwd: &'a Path,
    stack: Vec<OsString>,
}

impl<'a> ExpandIncludeFile<'a> {
    pub fn new(cwd: &'a Path, args: &[OsString]) -> Self {
        ExpandIncludeFile {
            stack: args.iter().rev().map(|a| a.to_owned()).collect(),
            cwd,
        }
    }
}

impl Iterator for ExpandIncludeFile<'_> {
    type Item = OsString;

    fn next(&mut self) -> Option<OsString> {
        loop {
            let arg = self.stack.pop()?;
            let file = match arg.split_prefix("@") {
                Some(arg) => self.cwd.join(arg),
                None => return Some(arg),
            };

            // According to gcc [1], @file means:
            //
            //     Read command-line options from file. The options read are
            //     inserted in place of the original @file option. If file does
            //     not exist, or cannot be read, then the option will be
            //     treated literally, and not removed.
            //
            //     Options in file are separated by whitespace. A
            //     whitespace character may be included in an option by
            //     surrounding the entire option in either single or double
            //     quotes. Any character (including a backslash) may be
            //     included by prefixing the character to be included with
            //     a backslash. The file may itself contain additional
            //     @file options; any such options will be processed
            //     recursively.
            //
            // So here we interpret any I/O errors as "just return this
            // argument". On a successful read the contents are tokenized using
            // the same rules GCC and Clang apply (quotes group an argument and
            // a backslash escapes the next character) and spliced into the
            // argument stream in place of the original `@file`. Because the
            // local and distributed commands are later reconstructed from the
            // parsed (expanded) arguments, the response file never needs to
            // exist on a remote machine, so such compilations can be both
            // cached and distributed.
            //
            // If the read fails we return the original `@file` argument, which
            // the parser treats as `TooHard` and refuses to cache, so we fall
            // back to invoking the compiler directly.
            //
            // [1]: https://gcc.gnu.org/onlinedocs/gcc/Overall-Options.html#Overall-Options
            let contents = match File::open(&file).and_then(io::read_to_string) {
                Ok(contents) => contents,
                Err(e) => {
                    debug!("failed to read @-file `{}`: {}", file.display(), e);
                    return Some(arg);
                }
            };
            let new_args = split_gnu_response_file_args(&contents);
            self.stack.extend(new_args.into_iter().rev());
        }
    }
}

/// Split the contents of a GCC/Clang `@response` file into arguments.
///
/// This mirrors `llvm::cl::TokenizeGNUCommandLine`, the routine Clang (and,
/// equivalently, GCC) uses to parse response files:
///
///  - Arguments are separated by whitespace.
///  - A single- or double-quoted string is part of a single argument; the
///    surrounding quotes are removed and may abut unquoted text (`a"b"c` is one
///    argument `abc`).
///  - A backslash escapes the following character, which is taken literally.
///    Backslashes are literal inside single quotes, but still escape inside
///    double quotes.
///  - Empty quoted strings (`""`) produce no argument. This matches Clang;
///    GCC's `buildargv` would instead emit an empty argument, but a bare `""`
///    argument is meaningless to a compiler so the difference is immaterial.
///
/// Whitespace is restricted to ASCII, matching the compilers' own tokenizers
/// (a non-ASCII Unicode space inside a filename must not split an argument).
fn split_gnu_response_file_args(contents: &str) -> Vec<OsString> {
    let mut args = Vec::new();
    let mut token = String::new();
    let mut chars = contents.chars();

    while let Some(c) = chars.next() {
        match c {
            c if c.is_ascii_whitespace() => {
                if !token.is_empty() {
                    args.push(OsString::from(std::mem::take(&mut token)));
                }
            }
            '\\' => {
                // A backslash escapes the next character, if any.
                if let Some(next) = chars.next() {
                    token.push(next);
                }
            }
            '\'' | '"' => {
                let quote = c;
                while let Some(qc) = chars.next() {
                    if qc == quote {
                        break;
                    }
                    // Backslash escapes inside double-quoted strings only.
                    if quote == '"' && qc == '\\' {
                        if let Some(next) = chars.next() {
                            token.push(next);
                        }
                    } else {
                        token.push(qc);
                    }
                }
            }
            c => token.push(c),
        }
    }

    if !token.is_empty() {
        args.push(OsString::from(token));
    }

    args
}

#[cfg(test)]
mod test;
