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

//! Shared GCC/Clang preprocessing and compile-command construction.

use super::ARCH_FLAG;
use crate::compiler::c::{CCompilerKind, ParsedArguments};
use crate::compiler::{Cacheable, ColorMode, Language, SingleCompileCommand};
use crate::dist;
use crate::errors::*;
use crate::mock_command::{CommandCreatorSync, RunCommand};
use crate::util::run_input_output;
use log::Level::Trace;
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process;

#[allow(clippy::too_many_arguments)]
pub(super) fn preprocess_cmd<F, T>(
    cmd: &mut T,
    parsed_args: &ParsedArguments,
    arch_args: &[OsString],
    cwd: &Path,
    env_vars: &[(OsString, OsString)],
    may_dist: bool,
    kind: CCompilerKind,
    rewrite_includes_only: bool,
    ignorable_whitespace_flags: Vec<String>,
    language_to_arg: F,
) where
    F: Fn(Language) -> Option<&'static str>,
    T: RunCommand,
{
    let language = language_to_arg(parsed_args.language);
    if let Some(lang) = &language {
        cmd.arg("-x").arg(lang);
    }
    cmd.arg("-E");
    // When performing distributed compilation, line number info is important for error
    // reporting and to not cause spurious compilation failure (e.g. no exceptions build
    // fails due to exceptions transitively included in the stdlib).
    // With -fprofile-generate line number information is important, so don't use -P.
    if !may_dist && !parsed_args.profile_generate {
        cmd.args(&ignorable_whitespace_flags);
    }
    if rewrite_includes_only {
        if parsed_args.suppress_rewrite_includes_only {
            if log_enabled!(Trace) {
                trace!("preprocess: pedantic arguments disable rewrite_includes_only");
            }
        } else {
            match kind {
                CCompilerKind::Clang => {
                    cmd.arg("-frewrite-includes");
                }
                CCompilerKind::Gcc => {
                    cmd.arg("-fdirectives-only");
                }
                _ => {}
            }
        }
    }

    cmd.args(&parsed_args.preprocessor_args)
        .args(&parsed_args.dependency_args)
        .args(&parsed_args.common_args)
        .args(arch_args);
    if parsed_args.double_dash_input {
        cmd.arg("--");
    }
    cmd.arg(&parsed_args.input)
        .env_clear()
        .envs(env_vars.to_vec())
        .current_dir(cwd);
}

#[allow(clippy::too_many_arguments)]
pub async fn preprocess<F, T>(
    creator: &T,
    executable: &Path,
    parsed_args: &ParsedArguments,
    cwd: &Path,
    env_vars: &[(OsString, OsString)],
    may_dist: bool,
    kind: CCompilerKind,
    rewrite_includes_only: bool,
    ignorable_whitespace_flags: Vec<String>,
    language_to_arg: F,
) -> Result<process::Output>
where
    F: Fn(Language) -> Option<&'static str>,
    T: CommandCreatorSync,
{
    trace!("preprocess");
    let run_pass = |parsed_args: &ParsedArguments, arch_args: &[OsString], may_dist: bool| {
        let mut cmd = creator.clone().new_command_sync(executable);
        preprocess_cmd(
            &mut cmd,
            parsed_args,
            arch_args,
            cwd,
            env_vars,
            may_dist,
            kind.clone(),
            rewrite_includes_only,
            ignorable_whitespace_flags.clone(),
            &language_to_arg,
        );
        if log_enabled!(Trace) {
            trace!("preprocess: {:?}", cmd);
        }
        run_input_output(cmd, None)
    };
    if !parsed_args.is_multiarch() {
        return run_pass(parsed_args, &parsed_args.arch_args, may_dist).await;
    }

    // Like ccache, one pass per architecture so each output sees the macros that
    // target defines. No dist line markers: multi-arch is never distributed.
    // Run the architecture passes sequentially within one compiler job.
    // Concurrent passes multiply Clang's memory use and retain every output
    // until all children complete. Only the final pass writes the shared
    // depfile and diagnostics, matching the multi-arch compiler behavior.
    let archs = parsed_args.archs();
    let (_, others) = archs
        .split_last()
        .expect("a multi-arch compilation has several architectures");
    let writing_no_file = ParsedArguments {
        dependency_args: vec![],
        common_args: without_output_files(&parsed_args.common_args),
        preprocessor_args: without_output_files(&parsed_args.preprocessor_args),
        ..parsed_args.clone()
    };
    let mut output = process::Output {
        status: Default::default(),
        stdout: vec![],
        stderr: vec![],
    };
    let mut failed = None;
    for (index, arch) in archs.iter().enumerate() {
        let pass_args = if index == others.len() {
            parsed_args
        } else {
            &writing_no_file
        };
        let arch_args = [ARCH_FLAG.into(), (*arch).clone()];
        let mut pass = match run_pass(pass_args, &arch_args, false).await {
            Ok(pass) => pass,
            Err(e) => match e.downcast::<ProcessError>() {
                Ok(ProcessError(mut pass)) => {
                    output.stderr.append(&mut pass.stderr);
                    failed.get_or_insert(pass);
                    continue;
                }
                Err(e) => return Err(e),
            },
        };
        if pass.stdout.last() != Some(&b'\n') {
            pass.stdout.push(b'\n');
        }
        // Counting lines rather than bytes keeps the boundaries unambiguous
        // without depending on the basedirs stripped from the paths later.
        let lines = pass.stdout.iter().filter(|&&b| b == b'\n').count();
        output.stdout.extend_from_slice(
            format!("#pragma sccache arch {} {lines}\n", arch.to_string_lossy()).as_bytes(),
        );
        output.stdout.append(&mut pass.stdout);
        output.status = pass.status;
        output.stderr.append(&mut pass.stderr);
    }
    if let Some(mut failed) = failed {
        failed.stderr = output.stderr;
        return Err(ProcessError(failed).into());
    }
    Ok(output)
}

/// Drops the arguments that make the preprocessor write a file.
pub(super) fn without_output_files(args: &[OsString]) -> Vec<OsString> {
    let writes_file = |arg: &OsString| arg.to_str().is_some_and(|arg| arg.starts_with("-M"));
    let mut kept = vec![];
    let mut args = args.iter().peekable();
    while let Some(arg) = args.next() {
        if arg == "--serialize-diagnostics" {
            args.next();
        } else if arg == "-Xpreprocessor" && args.peek().is_some_and(|next| writes_file(next)) {
            let flag = args.next().expect("peeked");
            if ["-MF", "-MT", "-MQ"].iter().any(|f| flag == f)
                && args.next_if(|next| *next == "-Xpreprocessor").is_some()
            {
                args.next();
            }
        } else if !arg
            .to_str()
            .and_then(|arg| arg.strip_prefix("-Wp,"))
            .is_some_and(|wp| wp.split(',').any(|part| part.starts_with("-M")))
        {
            kept.push(arg.clone());
        }
    }
    kept
}

#[allow(clippy::too_many_arguments)]
pub fn generate_compile_commands<F>(
    path_transformer: &mut dist::PathTransformer,
    executable: &Path,
    parsed_args: &ParsedArguments,
    cwd: &Path,
    env_vars: &[(OsString, OsString)],
    kind: CCompilerKind,
    rewrite_includes_only: bool,
    language_to_arg: F,
) -> Result<(
    SingleCompileCommand,
    Option<dist::CompileCommand>,
    Cacheable,
)>
where
    F: Fn(Language) -> Option<&'static str>,
{
    // Unused arguments
    #[cfg(not(feature = "dist-client"))]
    {
        let _ = path_transformer;
        let _ = kind;
        let _ = rewrite_includes_only;
    }

    let out_file = match parsed_args.outputs.get("obj") {
        Some(obj) => &obj.path,
        None => return Err(anyhow!("Missing object file output")),
    };

    // Pass the language explicitly as we might have gotten it from the
    // command line.
    let language = language_to_arg(parsed_args.language);
    let mut arguments: Vec<OsString> = vec![];
    if let Some(lang) = &language {
        arguments.extend(vec!["-x".into(), lang.into()]);
    }
    arguments.extend(vec![
        parsed_args.compilation_flag.clone(),
        "-o".into(),
        out_file.into(),
    ]);
    arguments.extend_from_slice(&parsed_args.preprocessor_args);
    arguments.extend_from_slice(&parsed_args.dependency_args);
    arguments.extend_from_slice(&parsed_args.unhashed_args);
    arguments.extend_from_slice(&parsed_args.common_args);
    arguments.extend_from_slice(&parsed_args.arch_args);

    if matches!(parsed_args.color_mode, ColorMode::On | ColorMode::Auto) {
        arguments.push("-fdiagnostics-color=always".into());
    }
    if parsed_args.double_dash_input {
        arguments.push("--".into());
    }
    arguments.push(parsed_args.input.clone().into());

    trace!(
        "compile: {} {}",
        executable.to_string_lossy(),
        arguments.join(OsStr::new(" ")).to_string_lossy()
    );

    #[cfg(feature = "dist-client")]
    let has_verbose_flag = arguments.contains(&OsString::from("-v"))
        || arguments.contains(&OsString::from("--verbose"));

    let command = SingleCompileCommand {
        executable: executable.to_owned(),
        arguments,
        env_vars: env_vars.to_owned(),
        cwd: cwd.to_owned(),
        share_jobserver: false,
    };

    #[cfg(not(feature = "dist-client"))]
    let dist_command = None;
    #[cfg(feature = "dist-client")]
    // 1. Compilations with -v|--verbose must be run locally, since the verbose
    //    output is parsed by tools like CMake and must reflect the local toolchain
    // 2. ClangCUDA cannot be dist-compiled because Clang has separate host and
    //    device preprocessor outputs and cannot compile preprocessed CUDA files.
    // 3. The dist command does not carry the -arch flags, so a multi-arch
    //    compilation would come back with a single-arch object.
    // 4. Clang PCH consumers need the serialized AST and local compiler context;
    //    the distributed preprocessed command does not preserve -include-pch.
    let dist_command = if has_verbose_flag
        || parsed_args.language == Language::Cuda
        || parsed_args.is_multiarch()
        || (kind == CCompilerKind::Clang
            && parsed_args.preprocessor_args.iter().any(|arg| arg == "-include-pch"))
    {
        None
    } else {
        (|| {
            // https://gcc.gnu.org/onlinedocs/gcc-4.9.0/gcc/Overall-Options.html
            let mut language: Option<String> =
                language_to_arg(parsed_args.language).map(|lang| lang.into());
            if rewrite_includes_only || parsed_args.language.is_c_like_header() {
            } else if let Some(processed_lang) = parsed_args.language.to_c_preprocessed_language() {
                language = Some(language_to_arg(processed_lang)?.into());
            } else if parsed_args.language.needs_c_preprocessing() {
                language.as_mut()?.push_str("-cpp-output");
            }

            let mut arguments: Vec<String> = vec![];
            // Language needs to be before input
            if let Some(lang) = &language {
                arguments.extend(vec!["-x".into(), lang.into()]);
            }
            arguments.extend(vec![
                parsed_args.compilation_flag.clone().into_string().ok()?,
                path_transformer.as_dist(&parsed_args.input)?,
                "-o".into(),
                path_transformer.as_dist(out_file)?,
            ]);
            if let CCompilerKind::Gcc = kind {
                // From https://gcc.gnu.org/onlinedocs/gcc/Preprocessor-Options.html:
                //
                // -fdirectives-only
                //
                //     [...]
                //
                //     With -fpreprocessed, predefinition of command line and most
                //     builtin macros is disabled. Macros such as __LINE__, which
                //     are contextually dependent, are handled normally. This
                //     enables compilation of files previously preprocessed with -E
                //     -fdirectives-only.
                //
                // Which is exactly what we do :-)
                if rewrite_includes_only && !parsed_args.suppress_rewrite_includes_only {
                    arguments.push("-fdirectives-only".into());
                }
                arguments.push("-fpreprocessed".into());
            }
            arguments.extend(dist::osstrings_to_strings(&parsed_args.common_args)?);
            Some(dist::CompileCommand {
                executable: path_transformer.as_dist(executable)?,
                arguments,
                env_vars: dist::osstring_tuples_to_strings(env_vars)?,
                cwd: path_transformer.as_dist_abs(cwd)?,
            })
        })()
    };

    Ok((command, dist_command, Cacheable::Yes))
}
