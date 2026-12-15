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

use fs::File;
use itertools::assert_equal;
use std::io::Write;
use std::sync::{Arc, Mutex};

use super::*;
use super::commands::{preprocess_cmd, without_output_files};
use crate::compiler::*;
use crate::mock_command::*;
use crate::server;
use crate::test::mock_storage::MockStorage;
use crate::test::utils::*;

use temp_env::{with_var, with_var_unset};

fn parse_arguments_(
    arguments: Vec<String>,
    plusplus: bool,
) -> CompilerArguments<ParsedArguments> {
    let args = arguments.iter().map(OsString::from).collect::<Vec<_>>();
    parse_arguments(&args, ".".as_ref(), &ARGS[..], plusplus, CCompilerKind::Gcc)
}

fn parse_arguments_clang(
    arguments: Vec<String>,
    plusplus: bool,
) -> CompilerArguments<ParsedArguments> {
    let args = arguments.iter().map(OsString::from).collect::<Vec<_>>();
    parse_arguments(
        &args,
        ".".as_ref(),
        &ARGS[..],
        plusplus,
        CCompilerKind::Clang,
    )
}

#[test]
fn test_parse_arguments_simple() {
    let args = stringvec!["-c", "foo.c", "-o", "foo.o"];
    let ParsedArguments {
        input,
        language,
        compilation_flag,
        outputs,
        preprocessor_args,
        msvc_show_includes,
        common_args,
        ..
    } = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo.c"), input.to_str());
    assert_eq!(Language::C, language);
    assert_eq!(Some("-c"), compilation_flag.to_str());
    assert_map_contains!(
        outputs,
        (
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false
            }
        )
    );
    assert!(preprocessor_args.is_empty());
    assert!(common_args.is_empty());
    assert!(!msvc_show_includes);
}

#[test]
fn test_parse_arguments_external_assembler() {
    // GCC has no integrated assembler, so `as` is always part of what
    // produced the object file.
    let args = stringvec!["-c", "foo.c", "-o", "foo.o"];
    match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => assert!(args.uses_external_assembler),
        o => panic!("Got unexpected parse result: {:?}", o),
    }
}

#[test]
fn test_parse_arguments_default_name() {
    let args = stringvec!["-c", "foo.c"];
    let ParsedArguments {
        input,
        language,
        outputs,
        preprocessor_args,
        msvc_show_includes,
        common_args,
        ..
    } = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo.c"), input.to_str());
    assert_eq!(Language::C, language);
    assert_map_contains!(
        outputs,
        (
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false
            }
        )
    );
    assert!(preprocessor_args.is_empty());
    assert!(common_args.is_empty());
    assert!(!msvc_show_includes);
}

#[test]
fn test_parse_arguments_default_outputdir() {
    let args = stringvec!["-c", "/tmp/foo.c"];
    let ParsedArguments { outputs, .. } = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_map_contains!(
        outputs,
        (
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false
            }
        )
    );
}

#[test]
fn test_parse_arguments_objc_header_language() {
    let args = stringvec!["-x", "objective-c-header", "-c", "foo.h", "-o", "foo.o"];
    let ParsedArguments {
        input,
        language,
        compilation_flag,
        outputs,
        preprocessor_args,
        msvc_show_includes,
        common_args,
        ..
    } = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo.h"), input.to_str());
    assert_eq!(Language::ObjectiveCHeader, language);
    assert_eq!(Some("-c"), compilation_flag.to_str());
    assert_map_contains!(
        outputs,
        (
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false
            }
        )
    );
    assert!(preprocessor_args.is_empty());
    assert!(common_args.is_empty());
    assert!(!msvc_show_includes);
}

#[test]
fn test_parse_arguments_split_dwarf() {
    let args = stringvec!["-gsplit-dwarf", "-c", "foo.cpp", "-o", "foo.o"];
    let ParsedArguments {
        input,
        language,
        outputs,
        preprocessor_args,
        msvc_show_includes,
        common_args,
        ..
    } = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    let mut common_and_arch_args = common_args.clone();
    common_and_arch_args.extend(common_args.clone());
    debug!("common_and_arch_args: {:?}", common_and_arch_args);
    assert_eq!(Some("foo.cpp"), input.to_str());
    assert_eq!(Language::Cxx, language);
    assert_map_contains!(
        outputs,
        (
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false
            }
        ),
        (
            "dwo",
            ArtifactDescriptor {
                path: "foo.dwo".into(),
                optional: true
            }
        )
    );
    assert!(preprocessor_args.is_empty());
    assert!(
        common_args.contains(&"-gsplit-dwarf".into())
            && common_args.contains(&"-D_gsplit_dwarf_path=foo.dwo".into())
    );
    assert!(!msvc_show_includes);
}

#[test]
fn test_parse_arguments_linker_options() {
    let args = stringvec![
        // is basically the same as `-z deps`
        "-Wl,--unresolved-symbols=report-all",
        "-z",
        "call-nop=suffix-nop",
        "-z",
        "deps",
        "-c",
        "foo.c",
        "-o",
        "foo.o"
    ];

    let ParsedArguments {
        input,
        language,
        outputs,
        preprocessor_args,
        msvc_show_includes,
        common_args,
        ..
    } = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo.c"), input.to_str());
    assert_eq!(Language::C, language);
    assert_map_contains!(
        outputs,
        (
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false
            }
        )
    );
    assert!(preprocessor_args.is_empty());
    assert_eq!(3, common_args.len());
    assert!(!msvc_show_includes);
}

#[test]
fn test_parse_arguments_coverage_outputs_gcno() {
    let args = stringvec!["--coverage", "-c", "foo.cpp", "-o", "foo.o"];
    let ParsedArguments {
        input,
        language,
        outputs,
        preprocessor_args,
        msvc_show_includes,
        common_args,
        profile_generate,
        ..
    } = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo.cpp"), input.to_str());
    assert_eq!(Language::Cxx, language);
    assert_map_contains!(
        outputs,
        (
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false
            }
        ),
        (
            "gcno",
            ArtifactDescriptor {
                path: PathBuf::from("foo.gcno"),
                optional: false
            }
        )
    );
    assert!(preprocessor_args.is_empty());
    assert_eq!(ovec!["--coverage"], common_args);
    assert!(!msvc_show_includes);
    assert!(profile_generate);
}

#[test]
fn test_parse_arguments_depfile_for_raw_assembly_gcc() {
    let args = stringvec!["-c", "foo.s", "-o", "foo.o", "-MD", "-MF", "foo.d"];
    let ParsedArguments {
        input,
        language,
        outputs,
        preprocessor_args,
        ..
    } = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo.s"), input.to_str());
    assert_eq!(Language::Assembler, language);
    assert_equal(
        outputs,
        vec![(
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false,
            },
        )],
    );
    assert!(preprocessor_args.is_empty());
}

#[test]
fn test_parse_arguments_depfile_for_preprocessed_c_clang() {
    let args = stringvec!["-c", "foo.i", "-o", "foo.o", "-MD", "-MF", "foo.d"];
    let ParsedArguments {
        input,
        language,
        outputs,
        preprocessor_args,
        ..
    } = match parse_arguments_clang(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo.i"), input.to_str());
    assert_eq!(Language::CPreprocessed, language);
    assert_equal(
        outputs,
        vec![(
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false,
            },
        )],
    );
    assert!(preprocessor_args.is_empty());
}

#[test]
fn test_parse_arguments_test_coverage_outputs_gcno() {
    let args = stringvec!["-ftest-coverage", "-c", "foo.cpp", "-o", "foo.o"];
    let ParsedArguments {
        input,
        language,
        outputs,
        preprocessor_args,
        msvc_show_includes,
        common_args,
        profile_generate,
        ..
    } = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo.cpp"), input.to_str());
    assert_eq!(Language::Cxx, language);
    assert_map_contains!(
        outputs,
        (
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false
            }
        ),
        (
            "gcno",
            ArtifactDescriptor {
                path: PathBuf::from("foo.gcno"),
                optional: false
            }
        )
    );
    assert!(preprocessor_args.is_empty());
    assert_eq!(ovec!["-ftest-coverage"], common_args);
    assert!(!msvc_show_includes);
    assert!(profile_generate);
}

#[test]
fn test_parse_arguments_profile_generate() {
    let args = stringvec!["-fprofile-generate", "-c", "foo.cpp", "-o", "foo.o"];
    let ParsedArguments {
        input,
        language,
        outputs,
        preprocessor_args,
        msvc_show_includes,
        common_args,
        profile_generate,
        ..
    } = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo.cpp"), input.to_str());
    assert_eq!(Language::Cxx, language);
    assert_map_contains!(
        outputs,
        (
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false
            }
        )
    );
    assert!(preprocessor_args.is_empty());
    assert_eq!(ovec!["-fprofile-generate"], common_args);
    assert!(!msvc_show_includes);
    assert!(profile_generate);
}

#[test]
fn test_firmware_metadata_and_code_mode_flags_are_preserved() {
    for clang in [false, true] {
        let args = stringvec![
            "-c", "foo.c", "-o", "foo.o", "-m16", "-march=i386",
            "-g", "-g0", "-fno-unwind-tables", "-fno-asynchronous-unwind-tables"
        ];
        let parsed = if clang {
            parse_arguments_clang(args, false)
        } else {
            parse_arguments_(args, false)
        };
        match parsed {
            CompilerArguments::Ok(args) => assert_eq!(
                ovec![
                    "-m16", "-march=i386", "-g", "-g0",
                    "-fno-unwind-tables", "-fno-asynchronous-unwind-tables"
                ],
                args.common_args
            ),
            other => panic!("Unexpected firmware parse result: {:?}", other),
        }
    }
}

#[test]
fn test_parse_arguments_extra() {
    let args = stringvec!["-c", "foo.cc", "-fabc", "-o", "foo.o", "-mxyz"];
    let ParsedArguments {
        input,
        language,
        outputs,
        preprocessor_args,
        msvc_show_includes,
        common_args,
        ..
    } = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo.cc"), input.to_str());
    assert_eq!(Language::Cxx, language);
    assert_map_contains!(
        outputs,
        (
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false
            }
        )
    );
    assert!(preprocessor_args.is_empty());
    assert_eq!(ovec!["-fabc", "-mxyz"], common_args);
    assert!(!msvc_show_includes);
}

#[test]
fn test_parse_arguments_values() {
    let args = stringvec![
        "-c", "foo.cxx", "-fabc", "-I", "include", "-o", "foo.o", "-include", "file"
    ];
    let ParsedArguments {
        input,
        language,
        outputs,
        preprocessor_args,
        msvc_show_includes,
        common_args,
        ..
    } = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo.cxx"), input.to_str());
    assert_eq!(Language::Cxx, language);
    assert_map_contains!(
        outputs,
        (
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false
            }
        )
    );
    assert_eq!(ovec!["-Iinclude", "-include", "file"], preprocessor_args);
    assert_eq!(ovec!["-fabc"], common_args);
    assert!(!msvc_show_includes);
}

#[test]
fn test_parse_arguments_preprocessor_args() {
    let args = stringvec![
        "-c",
        "foo.c",
        "-fabc",
        "-MF",
        "foo.o.d",
        "-o",
        "foo.o",
        "-MQ",
        "abc",
        "-nostdinc"
    ];
    let ParsedArguments {
        input,
        language,
        outputs,
        dependency_args,
        preprocessor_args,
        msvc_show_includes,
        common_args,
        ..
    } = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo.c"), input.to_str());
    assert_eq!(Language::C, language);
    assert_map_contains!(
        outputs,
        (
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false
            }
        ),
        (
            "d",
            ArtifactDescriptor {
                path: "foo.o.d".into(),
                optional: false
            }
        )
    );
    assert_eq!(ovec!["-MF", "foo.o.d"], dependency_args);
    assert_eq!(ovec!["-nostdinc"], preprocessor_args);
    assert_eq!(ovec!["-fabc"], common_args);
    assert!(!msvc_show_includes);
}

#[test]
fn test_parse_arguments_unhashed() {
    let unhashed_flags = stringvec!["-pipe"];

    for flag in unhashed_flags {
        let args = stringvec!["-c", "foo.c", "-o", "foo.o", flag];

        let a = match parse_arguments_(args, false) {
            CompilerArguments::Ok(args) => args,
            o => panic!("Got unexpected parse result: {:?} for flag: {:?}", o, flag),
        };

        assert_eq!(Language::C, a.language);
        assert!(a.preprocessor_args.is_empty());
        assert!(a.common_args.is_empty());
        assert_eq!(ovec![flag], a.unhashed_args,);
    }
}

#[test]
fn test_parse_arguments_double_dash() {
    let args = stringvec!["-c", "-o", "foo.o", "--", "foo.c"];
    let ParsedArguments {
        input,
        double_dash_input,
        common_args,
        ..
    } = match parse_arguments_(args.clone(), false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo.c"), input.to_str());
    // GCC doesn't support double dashes. If we got one, we'll pass them
    // through to GCC for it to error out.
    assert!(!double_dash_input);
    assert_eq!(ovec!["--"], common_args);

    let ParsedArguments {
        input,
        double_dash_input,
        common_args,
        ..
    } = match parse_arguments_clang(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo.c"), input.to_str());
    assert!(double_dash_input);
    assert!(common_args.is_empty());

    let args = stringvec!["-c", "-o", "foo.o", "foo.c", "--"];
    let ParsedArguments {
        input,
        double_dash_input,
        common_args,
        ..
    } = match parse_arguments_clang(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo.c"), input.to_str());
    // Double dash after input file is ignored.
    assert!(!double_dash_input);
    assert!(common_args.is_empty());

    let args = stringvec!["-c", "-o", "foo.o", "foo.c", "--", "bar.c"];
    assert_eq!(
        CompilerArguments::CannotCache("multiple input files", Some("[\"bar.c\"]".to_string())),
        parse_arguments_clang(args, false)
    );

    let args = stringvec!["-c", "-o", "foo.o", "foo.c", "--", "-fPIC"];
    assert_eq!(
        CompilerArguments::CannotCache("multiple input files", Some("[\"-fPIC\"]".to_string())),
        parse_arguments_clang(args, false)
    );
}

#[test]
fn test_parse_arguments_too_hard() {
    let too_hard_flags = stringvec![
        "-fstack-usage",
        "-fcallgraph-info",
        "-save-temps",
        "-save-temps=cwd",
        "-save-temps=obj",
        "--save-temps",
        "--save-temps=cwd",
        "--save-temps=obj"
    ];

    for flag in too_hard_flags {
        let args = stringvec!["-c", "foo.c", "-o", "foo.o", flag];

        match parse_arguments_(args, false) {
            CompilerArguments::CannotCache(reason, None) => {
                assert_eq!(reason, &flag);
            }
            o => {
                panic!("Got unexpected parse result: {:?} for flag: {:?}", o, flag);
            }
        }
    }
}

#[test]
fn test_parse_arguments_explicit_dep_target() {
    let args = stringvec![
        "-c", "foo.c", "-MT", "depfile", "-fabc", "-MF", "foo.o.d", "-o", "foo.o"
    ];
    let ParsedArguments {
        input,
        language,
        outputs,
        dependency_args,
        msvc_show_includes,
        common_args,
        ..
    } = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo.c"), input.to_str());
    assert_eq!(Language::C, language);
    assert_map_contains!(
        outputs,
        (
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false
            }
        ),
        (
            "d",
            ArtifactDescriptor {
                path: "foo.o.d".into(),
                optional: false
            }
        )
    );
    assert_eq!(ovec!["-MF", "foo.o.d"], dependency_args);
    assert_eq!(ovec!["-fabc"], common_args);
    assert!(!msvc_show_includes);
}

#[test]
fn test_parse_arguments_explicit_dep_target_needed() {
    let args = stringvec![
        "-c", "foo.c", "-MT", "depfile", "-fabc", "-MF", "foo.o.d", "-o", "foo.o", "-MD"
    ];
    let ParsedArguments {
        input,
        language,
        outputs,
        dependency_args,
        preprocessor_args,
        msvc_show_includes,
        common_args,
        ..
    } = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo.c"), input.to_str());
    assert_eq!(Language::C, language);
    assert_map_contains!(
        outputs,
        (
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false
            }
        ),
        (
            "d",
            ArtifactDescriptor {
                path: "foo.o.d".into(),
                optional: false
            }
        )
    );
    assert_eq!(
        ovec!["-MF", "foo.o.d", "-MD", "-MT", "depfile"],
        dependency_args
    );
    assert!(preprocessor_args.is_empty());
    assert_eq!(ovec!["-fabc"], common_args);
    assert!(!msvc_show_includes);
}

#[test]
fn test_parse_arguments_explicit_mq_dep_target_needed() {
    let args = stringvec![
        "-c", "foo.c", "-MQ", "depfile", "-fabc", "-MF", "foo.o.d", "-o", "foo.o", "-MD"
    ];
    let ParsedArguments {
        input,
        language,
        outputs,
        dependency_args,
        preprocessor_args,
        msvc_show_includes,
        common_args,
        ..
    } = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo.c"), input.to_str());
    assert_eq!(Language::C, language);
    assert_map_contains!(
        outputs,
        (
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false
            }
        ),
        (
            "d",
            ArtifactDescriptor {
                path: "foo.o.d".into(),
                optional: false
            }
        )
    );
    assert_eq!(
        ovec!["-MF", "foo.o.d", "-MD", "-MQ", "depfile"],
        dependency_args
    );
    assert!(preprocessor_args.is_empty());
    assert_eq!(ovec!["-fabc"], common_args);
    assert!(!msvc_show_includes);
}

#[test]
fn test_parse_arguments_diagnostics_color() {
    fn get_color_mode(color_flag: &str) -> ColorMode {
        let args = stringvec!["-c", "foo.c", color_flag];
        match parse_arguments_(args, false) {
            CompilerArguments::Ok(args) => args.color_mode,
            o => panic!("Got unexpected parse result: {:?}", o),
        }
    }

    assert_eq!(get_color_mode("-fdiagnostics-color=always"), ColorMode::On);
    assert_eq!(get_color_mode("-fdiagnostics-color=never"), ColorMode::Off);
    assert_eq!(get_color_mode("-fdiagnostics-color=auto"), ColorMode::Auto);
    assert_eq!(get_color_mode("-fno-diagnostics-color"), ColorMode::Off);
    assert_eq!(get_color_mode("-fdiagnostics-color"), ColorMode::On);
}

#[test]
fn color_mode_preprocess() {
    let args = stringvec!["-c", "foo.c", "-fdiagnostics-color"];
    let args = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };

    assert!(!args.common_args.contains(&"-fdiagnostics-color".into()));
}

fn preprocess_archs<A>(
    archs: &[&str],
    answer: A,
) -> (Result<process::Output>, Vec<Vec<OsString>>)
where
    A: Fn(&[OsString]) -> Result<MockChild> + Clone + Send + 'static,
{
    preprocess_archs_with(archs, &[], answer)
}

fn preprocess_archs_with<A>(
    archs: &[&str],
    extra_args: &[&str],
    answer: A,
) -> (Result<process::Output>, Vec<Vec<OsString>>)
where
    A: Fn(&[OsString]) -> Result<MockChild> + Clone + Send + 'static,
{
    let mut args = archs
        .iter()
        .flat_map(|arch| ["-arch".to_owned(), arch.to_string()])
        .collect::<Vec<_>>();
    args.extend(stringvec!["-c", "foo.c"]);
    args.extend(extra_args.iter().map(|arg| arg.to_string()));
    let parsed_args = with_var(
        "SCCACHE_CACHE_MULTIARCH",
        Some("1"),
        || match parse_arguments_(args, false) {
            CompilerArguments::Ok(args) => args,
            o => panic!("Got unexpected parse result: {:?}", o),
        },
    );
    let creator = new_creator();
    let seen = Arc::new(Mutex::new(vec![]));
    for _ in 0..parsed_args.archs().len().max(1) {
        let seen = seen.clone();
        let answer = answer.clone();
        next_command_calls(&creator, move |args| {
            seen.lock().unwrap().push(args.to_vec());
            answer(args)
        });
    }
    let output = single_threaded_runtime().block_on(preprocess(
        &creator,
        Path::new("gcc"),
        &parsed_args,
        Path::new(""),
        &[],
        true,
        CCompilerKind::Gcc,
        true,
        vec!["-P".to_owned()],
        language_to_gcc_arg,
    ));
    let seen = seen.lock().unwrap().clone();
    (output, seen)
}

fn answer_arch(args: &[OsString]) -> Result<MockChild> {
    let arch = args
        .iter()
        .skip_while(|a| *a != "-arch")
        .nth(1)
        .map(|a| a.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(MockChild::new(exit_status(0), format!("out {arch}\n"), ""))
}

#[test]
fn test_preprocess_passes_per_arch() {
    let single = |arch_args: Vec<OsString>| {
        let mut args = ovec!["-x", "c", "-E", "-fdirectives-only"];
        args.extend(arch_args);
        args.push("foo.c".into());
        args
    };
    let multi = |arch: &str| {
        ovec![
            "-x",
            "c",
            "-E",
            "-P",
            "-fdirectives-only",
            "-arch",
            arch,
            "foo.c"
        ]
    };
    let cases: &[(&[&str], Vec<Vec<OsString>>)] = &[
        (&[], vec![single(vec![])]),
        (&["arm64"], vec![single(ovec!["-arch", "arm64"])]),
        (
            &["arm64", "arm64"],
            vec![single(ovec!["-arch", "arm64", "-arch", "arm64"])],
        ),
        (&["x86_64", "arm64"], vec![multi("x86_64"), multi("arm64")]),
        (
            &["x86_64", "arm64", "x86_64"],
            vec![multi("x86_64"), multi("arm64")],
        ),
        (
            &["x86_64", "arm64", "arm64e"],
            vec![multi("x86_64"), multi("arm64"), multi("arm64e")],
        ),
    ];
    for (archs, expected) in cases {
        let (output, passes) = preprocess_archs(archs, answer_arch);
        output.unwrap();
        assert_eq!(&passes, expected, "-arch {:?}", archs);
    }
}

#[test]
fn test_preprocess_output_per_arch() {
    let (output, _) = preprocess_archs(&["arm64"], answer_arch);
    assert_eq!(output.unwrap().stdout, b"out arm64\n");

    let (output, _) = preprocess_archs(&["x86_64", "arm64"], |args: &[OsString]| {
        let (arch_output, warning) = if args.iter().any(|a| a == "arm64") {
            ("out arm64, without final newline", "arm64 warning\n")
        } else {
            ("out x86_64\n", "x86_64 warning\n")
        };
        Ok(MockChild::new(exit_status(0), arch_output, warning))
    });
    let output = output.unwrap();
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "#pragma sccache arch x86_64 1\nout x86_64\n\
         #pragma sccache arch arm64 1\nout arm64, without final newline\n"
    );
    assert_eq!(output.stderr, b"x86_64 warning\narm64 warning\n");
}

#[test]
fn test_preprocess_multiarch_output_independent_of_basedir() {
    let stripped = |basedir: &'static str| {
        let (output, _) = preprocess_archs(&["x86_64", "arm64"], move |_: &[OsString]| {
            let marker = format!("# 1 \"{basedir}src/foo.c\"\n");
            Ok(MockChild::new(exit_status(0), marker, ""))
        });
        let output = output.unwrap().stdout;
        crate::util::strip_basedirs(&output, &[basedir.as_bytes().to_vec()]).into_owned()
    };
    assert_eq!(stripped("/a/"), stripped("/b/longer/checkout/"));
}

#[test]
fn test_preprocess_multiarch_writes_output_files_once() {
    let file_args = [
        "-MD",
        "-MF",
        "foo.d",
        "-MT",
        "foo.o",
        "--serialize-diagnostics",
        "foo.dia",
        "-Wp,-MMD,bar.d",
        "-Xpreprocessor",
        "-MF",
        "-Xpreprocessor",
        "baz.d",
    ];
    let (output, passes) =
        preprocess_archs_with(&["x86_64", "arm64", "arm64e"], &file_args, answer_arch);
    output.unwrap();
    let (last, others) = passes.split_last().unwrap();
    for pass in others {
        for arg in pass {
            assert!(
                !file_args.iter().any(|file_arg| arg == file_arg),
                "{arg:?} in {pass:?}"
            );
        }
    }
    for file_arg in ["-MD", "-MF", "foo.d", "-Wp,-MMD,bar.d", "baz.d"] {
        assert!(
            last.iter().any(|arg| arg == file_arg),
            "{file_arg} in {last:?}"
        );
    }
}

#[test]
fn test_without_output_files() {
    assert_eq!(
        without_output_files(&ovec![
            "-DFOO",
            "--serialize-diagnostics",
            "foo.dia",
            "-Wp,-MD,foo.d",
            "-Wp,-DBAR",
            "-Xpreprocessor",
            "-MF",
            "-Xpreprocessor",
            "foo.d",
            "-Xpreprocessor",
            "-MP",
            "-Xpreprocessor",
            "-DBAZ",
            "-Wall"
        ]),
        ovec!["-DFOO", "-Wp,-DBAR", "-Xpreprocessor", "-DBAZ", "-Wall"]
    );
}

#[test]
fn test_preprocess_failing_arch_pass() {
    let archs = ["x86_64", "arm64", "arm64e"];
    #[cfg(unix)]
    let failure = 1 << 8;
    #[cfg(not(unix))]
    let failure = 1;
    let (output, passes) = preprocess_archs(&archs, move |args: &[OsString]| {
        if args.iter().any(|a| a == "arm64") {
            Ok(MockChild::new(
                exit_status(failure),
                "partial",
                "arm64 error\n",
            ))
        } else {
            let arch = if args.iter().any(|a| a == "arm64e") {
                "arm64e"
            } else {
                "x86_64"
            };
            Ok(MockChild::new(
                exit_status(0),
                format!("out {arch}\n"),
                format!("{arch} warning\n"),
            ))
        }
    });
    assert_eq!(passes.len(), 3);
    let ProcessError(output) = output.unwrap_err().downcast::<ProcessError>().unwrap();
    assert_eq!(output.status, exit_status(failure));
    assert_eq!(
        output.stderr,
        b"x86_64 warning\narm64 error\narm64e warning\n"
    );
}

#[cfg(unix)]
#[test]
fn test_preprocess_multiarch_preserves_signal_status() {
    use std::os::unix::process::ExitStatusExt;

    let (result, passes) = preprocess_archs(&["x86_64", "arm64"], |args| {
        if args.iter().any(|a| a == "arm64") {
            Ok(MockChild::new(
                exit_status(11),
                "partial",
                "arm64 preprocessor crashed\n",
            ))
        } else {
            answer_arch(args)
        }
    });

    assert_eq!(passes.len(), 2);
    let ProcessError(output) = result.unwrap_err().downcast::<ProcessError>().unwrap();
    assert_eq!(output.status.signal(), Some(11));
    assert_eq!(output.stderr, b"arm64 preprocessor crashed\n");
}

#[test]
fn test_parsed_archs() {
    let archs = |archs: &[&str]| {
        let mut args = archs
            .iter()
            .flat_map(|arch| ["-arch".to_owned(), arch.to_string()])
            .collect::<Vec<_>>();
        args.extend(stringvec!["-c", "foo.c"]);
        let parsed_args = match parse_arguments_(args, false) {
            CompilerArguments::Ok(args) => args,
            o => panic!("Got unexpected parse result: {:?}", o),
        };
        let archs = parsed_args
            .archs()
            .into_iter()
            .map(|arch| arch.to_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        (archs, parsed_args.is_multiarch())
    };
    with_var("SCCACHE_CACHE_MULTIARCH", Some("1"), || {
        assert_eq!(archs(&[]), (vec![], false));
        assert_eq!(archs(&["arm64"]), (stringvec!["arm64"], false));
        assert_eq!(archs(&["arm64", "arm64"]), (stringvec!["arm64"], false));
        assert_eq!(
            archs(&["x86_64", "arm64", "x86_64"]),
            (stringvec!["x86_64", "arm64"], true)
        );
        assert_eq!(
            archs(&["x86_64", "arm64", "arm64e"]),
            (stringvec!["x86_64", "arm64", "arm64e"], true)
        );
    });
}

#[test]
fn test_preprocess_double_dash_input() {
    let args = stringvec!["-c", "-o", "foo.o", "--", "foo.c"];
    let parsed_args = match parse_arguments_clang(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    let mut cmd = MockCommand {
        child: None,
        args: vec![],
    };
    preprocess_cmd(
        &mut cmd,
        &parsed_args,
        &parsed_args.arch_args,
        Path::new(""),
        &[],
        true,
        CCompilerKind::Clang,
        true,
        vec![],
        language_to_gcc_arg,
    );
    let expected_args = ovec!["-x", "c", "-E", "-frewrite-includes", "--", "foo.c"];
    assert_eq!(cmd.args, expected_args);
}

#[test]
fn pedantic_default() {
    let args = stringvec!["-pedantic", "-c", "foo.cc"];
    let parsed_args = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    let mut cmd = MockCommand {
        child: None,
        args: vec![],
    };
    preprocess_cmd(
        &mut cmd,
        &parsed_args,
        &parsed_args.arch_args,
        Path::new(""),
        &[],
        true,
        CCompilerKind::Gcc,
        true,
        vec![],
        language_to_gcc_arg,
    );
    // disable with extensions enabled
    assert!(!cmd.args.contains(&"-fdirectives-only".into()));
}

#[test]
fn pedantic_std() {
    let args = stringvec!["-pedantic-errors", "-c", "-std=c++14", "foo.cc"];
    let parsed_args = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    let mut cmd = MockCommand {
        child: None,
        args: vec![],
    };
    preprocess_cmd(
        &mut cmd,
        &parsed_args,
        &parsed_args.arch_args,
        Path::new(""),
        &[],
        true,
        CCompilerKind::Gcc,
        true,
        vec![],
        language_to_gcc_arg,
    );
    // no reason to disable it with no extensions enabled
    assert!(cmd.args.contains(&"-fdirectives-only".into()));
}

#[test]
fn pedantic_gnu() {
    let args = stringvec!["-pedantic-errors", "-c", "-std=gnu++14", "foo.cc"];
    let parsed_args = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    let mut cmd = MockCommand {
        child: None,
        args: vec![],
    };
    preprocess_cmd(
        &mut cmd,
        &parsed_args,
        &parsed_args.arch_args,
        Path::new(""),
        &[],
        true,
        CCompilerKind::Gcc,
        true,
        vec![],
        language_to_gcc_arg,
    );
    // disable with extensions enabled
    assert!(!cmd.args.contains(&"-fdirectives-only".into()));
}

#[test]
fn test_parse_arguments_dep_target_needed() {
    let args = stringvec![
        "-c", "foo.c", "-fabc", "-MF", "foo.o.d", "-o", "foo.o", "-MD"
    ];
    let ParsedArguments {
        input,
        language,
        outputs,
        dependency_args,
        msvc_show_includes,
        common_args,
        ..
    } = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo.c"), input.to_str());
    assert_eq!(Language::C, language);
    assert_map_contains!(
        outputs,
        (
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false
            }
        ),
        (
            "d",
            ArtifactDescriptor {
                path: "foo.o.d".into(),
                optional: false
            }
        )
    );
    assert_eq!(
        ovec!["-MF", "foo.o.d", "-MD", "-MT", "foo.o"],
        dependency_args
    );
    assert_eq!(ovec!["-fabc"], common_args);
    assert!(!msvc_show_includes);
}

#[test]
fn test_parse_arguments_dep_target_and_file_needed() {
    let args = stringvec!["-c", "foo/bar.c", "-fabc", "-o", "foo/bar.o", "-MMD"];
    let ParsedArguments {
        input,
        language,
        outputs,
        dependency_args,
        msvc_show_includes,
        common_args,
        ..
    } = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo/bar.c"), input.to_str());
    assert_eq!(Language::C, language);
    assert_map_contains!(
        outputs,
        (
            "obj",
            ArtifactDescriptor {
                path: PathBuf::from("foo/bar.o"),
                optional: false
            }
        )
    );
    assert_eq!(
        ovec!["-MMD", "-MT", "foo/bar.o", "-MF", "foo/bar.d"],
        dependency_args
    );
    assert_eq!(ovec!["-fabc"], common_args);
    assert!(!msvc_show_includes);
}

#[test]
fn test_parse_arguments_empty_args() {
    assert_eq!(
        CompilerArguments::NotCompilation,
        parse_arguments_(vec!(), false)
    );
}

#[test]
fn test_parse_arguments_not_compile() {
    assert_eq!(
        CompilerArguments::NotCompilation,
        parse_arguments_(stringvec!["-o", "foo"], false)
    );
}

#[test]
fn test_parse_arguments_too_many_inputs_single() {
    assert_eq!(
        CompilerArguments::CannotCache("multiple input files", Some("[\"bar.c\"]".to_string())),
        parse_arguments_(stringvec!["-c", "foo.c", "-o", "foo.o", "bar.c"], false)
    );
}

#[test]
fn test_parse_arguments_too_many_inputs_multiple() {
    assert_eq!(
        CompilerArguments::CannotCache(
            "multiple input files",
            Some("[\"bar.c\", \"baz.c\"]".to_string())
        ),
        parse_arguments_(
            stringvec!["-c", "foo.c", "-o", "foo.o", "bar.c", "baz.c"],
            false
        )
    );
}

#[test]
fn test_parse_arguments_link() {
    assert_eq!(
        CompilerArguments::NotCompilation,
        parse_arguments_(
            stringvec!["-shared", "foo.o", "-o", "foo.so", "bar.o"],
            false
        )
    );
}

#[test]
fn test_parse_arguments_fplugin() {
    assert_eq!(
        CompilerArguments::CannotCache("-fplugin", None),
        parse_arguments_(
            stringvec!["-c", "foo.c", "-fplugin=plugin.so", "-o", "foo.o"],
            false
        )
    );
    assert_eq!(
        CompilerArguments::CannotCache("-fplugin", None),
        parse_arguments_(
            stringvec!["-c", "foo.c", "-fplugin=libcc1plugin", "-o", "foo.o"],
            false
        )
    );
}

#[test]
fn test_parse_arguments_fcallgraph_info_with_markers() {
    assert_eq!(
        CompilerArguments::CannotCache("-fcallgraph-info", None),
        parse_arguments_(
            stringvec!["-c", "foo.c", "-fcallgraph-info=su,da", "-o", "foo.o"],
            false
        )
    );
}

#[test]
fn test_parse_arguments_pgo() {
    assert_eq!(
        CompilerArguments::CannotCache("-fprofile-use", None),
        parse_arguments_(
            stringvec!["-c", "foo.c", "-fprofile-use", "-o", "foo.o"],
            false
        )
    );
    assert_eq!(
        CompilerArguments::CannotCache("-fprofile-use", None),
        parse_arguments_(
            stringvec!["-c", "foo.c", "-fprofile-use=file", "-o", "foo.o"],
            false
        )
    );
}

#[test]
fn test_parse_arguments_cxx20_modules_unsupported() {
    // C++20 modules are not yet supported in GCC mode

    // -fmodules-ts - enables C++20 modules support in GCC
    assert_eq!(
        CompilerArguments::CannotCache("-fmodules-ts", None),
        parse_arguments_(
            stringvec!["-c", "foo.cpp", "-fmodules-ts", "-o", "foo.o"],
            false
        )
    );

    // -fmodules - older/clang-style modules flag
    assert_eq!(
        CompilerArguments::CannotCache("-fmodules", None),
        parse_arguments_(
            stringvec!["-c", "foo.cpp", "-fmodules", "-o", "foo.o"],
            false
        )
    );
}

#[test]
fn test_response_file_invalid_utf8_preserves_argument() {
    let td = tempfile::tempdir().unwrap();
    fs::write(td.path().join("args"), [0xff, 0xfe]).unwrap();
    let args = ovec!["@args", "-c", "foo.c"];
    assert_eq!(
        ExpandIncludeFile::new(td.path(), &args).collect::<Vec<_>>(),
        args
    );
}

#[test]
fn test_parse_arguments_response_file() {
    assert_eq!(
        CompilerArguments::CannotCache("@", None),
        parse_arguments_(stringvec!["-c", "foo.c", "@foo", "-o", "foo.o"], false)
    );
    assert_eq!(
        CompilerArguments::CannotCache("@", None),
        parse_arguments_(stringvec!["-c", "foo.c", "-o", "@foo"], false)
    );
}

#[test]
fn test_parse_index_store_path() {
    assert_eq!(
        CompilerArguments::CannotCache("-index-store-path", None),
        parse_arguments_(
            stringvec![
                "-c",
                "foo.c",
                "-index-store-path",
                "index.store",
                "-o",
                "foo.o"
            ],
            false
        )
    );
}

#[test]
fn test_parse_arguments_multiarch_cache_disabled() {
    with_var_unset("SCCACHE_CACHE_MULTIARCH", || {
        assert_eq!(
            CompilerArguments::CannotCache(
                "multiple different -arch, and SCCACHE_CACHE_MULTIARCH not set",
                None
            ),
            parse_arguments_(
                stringvec![
                    "-fPIC", "-arch", "arm64", "-arch", "i386", "-o", "foo.o", "-c", "foo.cpp"
                ],
                false
            )
        );
    });
}

#[test]
fn test_parse_arguments_multiple_arch() {
    match parse_arguments_(
        stringvec!["-arch", "arm64", "-o", "foo.o", "-c", "foo.cpp"],
        false,
    ) {
        CompilerArguments::Ok(_) => {}
        o => panic!("Got unexpected parse result: {:?}", o),
    }

    with_var("SCCACHE_CACHE_MULTIARCH", Some("1"), || {
        match parse_arguments_(
            stringvec![
                "-arch", "arm64", "-arch", "arm64", "-o", "foo.o", "-c", "foo.cpp"
            ],
            false,
        ) {
            CompilerArguments::Ok(_) => {}
            o => panic!("Got unexpected parse result: {:?}", o),
        }

        let args = stringvec![
            "-fPIC", "-arch", "arm64", "-arch", "i386", "-o", "foo.o", "-c", "foo.cpp"
        ];
        let ParsedArguments {
            input,
            language,
            compilation_flag,
            outputs,
            preprocessor_args,
            msvc_show_includes,
            common_args,
            arch_args,
            ..
        } = match parse_arguments_(args, false) {
            CompilerArguments::Ok(args) => args,
            o => panic!("Got unexpected parse result: {:?}", o),
        };
        assert_eq!(Some("foo.cpp"), input.to_str());
        assert_eq!(Language::Cxx, language);
        assert_eq!(Some("-c"), compilation_flag.to_str());
        assert_map_contains!(
            outputs,
            (
                "obj",
                ArtifactDescriptor {
                    path: "foo.o".into(),
                    optional: false
                }
            )
        );
        assert!(preprocessor_args.is_empty());
        assert_eq!(ovec!["-fPIC"], common_args);
        assert_eq!(ovec!["-arch", "arm64", "-arch", "i386"], arch_args);
        assert!(!msvc_show_includes);
    });
}

#[test]
fn at_signs() {
    let td = tempfile::Builder::new()
        .prefix("sccache")
        .tempdir()
        .unwrap();
    File::create(td.path().join("foo"))
        .unwrap()
        .write_all(
            b"\
        -c foo.c -o foo.o\
    ",
        )
        .unwrap();
    let arg = format!("@{}", td.path().join("foo").display());
    let ParsedArguments {
        input,
        language,
        outputs,
        preprocessor_args,
        msvc_show_includes,
        common_args,
        ..
    } = match parse_arguments_(vec![arg], false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo.c"), input.to_str());
    assert_eq!(Language::C, language);
    assert_map_contains!(
        outputs,
        (
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false
            }
        )
    );
    assert!(preprocessor_args.is_empty());
    assert!(common_args.is_empty());
    assert!(!msvc_show_includes);
}

#[test]
fn test_split_gnu_response_file_args() {
    // Plain whitespace separation, including newlines and tabs.
    assert_eq!(
        ovec!["-c", "foo.c", "-o", "foo.o"],
        split_gnu_response_file_args("-c foo.c\n\t-o  foo.o\n")
    );
    // Quotes group an argument and are stripped.
    assert_eq!(
        ovec!["-I", "/a path/with spaces", "-DFOO=bar baz"],
        split_gnu_response_file_args("-I \"/a path/with spaces\" '-DFOO=bar baz'")
    );
    // Quotes may abut unquoted text.
    assert_eq!(
        ovec!["-DA=a b c"],
        split_gnu_response_file_args("-DA=\"a b c\"")
    );
    // Backslash escapes the next character outside quotes.
    assert_eq!(
        ovec!["a b", "c\\d"],
        split_gnu_response_file_args("a\\ b c\\\\d")
    );
    // Backslash escapes inside double quotes but not single quotes.
    assert_eq!(
        ovec!["a\"b", "c\\d"],
        split_gnu_response_file_args("\"a\\\"b\" 'c\\d'")
    );
    // Empty quoted strings produce no argument.
    assert_eq!(
        ovec!["-c", "foo.c"],
        split_gnu_response_file_args("-c \"\" foo.c")
    );
    // Empty or whitespace-only input produces no arguments.
    assert!(split_gnu_response_file_args("").is_empty());
    assert!(split_gnu_response_file_args("   \n\t").is_empty());
    // A trailing backslash with nothing to escape is dropped.
    assert_eq!(ovec!["foo"], split_gnu_response_file_args("foo\\"));
    // A trailing backslash at the end of a double-quoted string is dropped.
    assert_eq!(ovec!["x"], split_gnu_response_file_args("\"x\\"));
    // An unterminated quote consumes the rest of the input as one argument.
    assert_eq!(ovec!["abc"], split_gnu_response_file_args("\"abc"));
    assert_eq!(ovec!["a b"], split_gnu_response_file_args("'a b"));
}

#[test]
fn test_parse_arguments_response_file_with_quotes() {
    // A response file containing quoted arguments (common with Clang) must
    // be expanded and remain cacheable.
    let td = tempfile::Builder::new()
        .prefix("sccache")
        .tempdir()
        .unwrap();
    File::create(td.path().join("args"))
        .unwrap()
        .write_all(b"-c foo.c -o foo.o \"-DGREETING=hello world\"\n")
        .unwrap();
    let arg = format!("@{}", td.path().join("args").display());
    let ParsedArguments {
        input,
        language,
        outputs,
        common_args,
        ..
    } = match parse_arguments_(vec![arg], false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo.c"), input.to_str());
    assert_eq!(Language::C, language);
    assert_map_contains!(
        outputs,
        (
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false
            }
        )
    );
    assert_eq!(ovec!["-DGREETING=hello world"], common_args);
}

#[test]
fn test_compile_simple() {
    let creator = new_creator();
    let f = TestFixture::new();
    let parsed_args = ParsedArguments {
        input: "foo.c".into(),
        double_dash_input: false,
        language: Language::C,
        compilation_flag: "-c".into(),
        depfile: None,
        outputs: vec![(
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false,
            },
        )]
        .into_iter()
        .collect(),
        dependency_args: vec![],
        preprocessor_args: vec![],
        common_args: vec![],
        arch_args: vec![],
        unhashed_args: vec![],
        extra_dist_files: vec![],
        extra_hash_files: vec![],
        uses_external_assembler: false,
        msvc_show_includes: false,
        profile_generate: false,
        color_mode: ColorMode::Auto,
        suppress_rewrite_includes_only: false,
        too_hard_for_preprocessor_cache_mode: None,
    };
    let runtime = single_threaded_runtime();
    let storage = MockStorage::new(None, false);
    let storage: std::sync::Arc<MockStorage> = std::sync::Arc::new(storage);
    let service = server::SccacheService::mock_with_storage(storage, runtime.handle().clone());
    let compiler = &f.bins[0];
    // Compiler invocation.
    next_command(&creator, Ok(MockChild::new(exit_status(0), "", "")));
    let mut path_transformer = dist::PathTransformer::new();
    let (command, dist_command, cacheable) = generate_compile_commands(
        &mut path_transformer,
        compiler,
        &parsed_args,
        f.tempdir.path(),
        &[],
        CCompilerKind::Gcc,
        false,
        language_to_gcc_arg,
    )
    .unwrap();
    #[cfg(feature = "dist-client")]
    assert!(dist_command.is_some());
    #[cfg(not(feature = "dist-client"))]
    assert!(dist_command.is_none());
    let _ = command.execute(&service, &creator).wait();
    assert_eq!(Cacheable::Yes, cacheable);
    // Ensure that we ran all processes.
    assert_eq!(0, creator.lock().unwrap().children.len());
}

#[test]
fn test_compile_simple_verbose_short() {
    let creator = new_creator();
    let f = TestFixture::new();
    let parsed_args = ParsedArguments {
        input: "foo.c".into(),
        double_dash_input: false,
        language: Language::C,
        compilation_flag: "-c".into(),
        depfile: None,
        outputs: vec![(
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false,
            },
        )]
        .into_iter()
        .collect(),
        dependency_args: vec![],
        preprocessor_args: vec![],
        common_args: vec!["-v".into()],
        arch_args: vec![],
        unhashed_args: vec![],
        extra_dist_files: vec![],
        extra_hash_files: vec![],
        uses_external_assembler: false,
        msvc_show_includes: false,
        profile_generate: false,
        color_mode: ColorMode::Auto,
        suppress_rewrite_includes_only: false,
        too_hard_for_preprocessor_cache_mode: None,
    };
    let runtime = single_threaded_runtime();
    let storage = MockStorage::new(None, false);
    let storage: std::sync::Arc<MockStorage> = std::sync::Arc::new(storage);
    let service = server::SccacheService::mock_with_storage(storage, runtime.handle().clone());
    let compiler = &f.bins[0];
    // Compiler invocation.
    next_command(&creator, Ok(MockChild::new(exit_status(0), "", "")));
    let mut path_transformer = dist::PathTransformer::new();
    let (command, dist_command, cacheable) = generate_compile_commands(
        &mut path_transformer,
        compiler,
        &parsed_args,
        f.tempdir.path(),
        &[],
        CCompilerKind::Gcc,
        false,
        language_to_gcc_arg,
    )
    .unwrap();
    // -v should never generate a dist_command
    assert!(dist_command.is_none());
    let _ = command.execute(&service, &creator).wait();
    assert_eq!(Cacheable::Yes, cacheable);
    // Ensure that we ran all processes.
    assert_eq!(0, creator.lock().unwrap().children.len());
}

#[test]
#[cfg(feature = "dist-client")]
fn test_compile_multiarch_is_not_distributed() {
    let f = TestFixture::new();
    let dist_command = |args: Vec<String>| {
        let parsed_args = match parse_arguments_(args, false) {
            CompilerArguments::Ok(args) => args,
            o => panic!("Got unexpected parse result: {:?}", o),
        };
        let mut path_transformer = dist::PathTransformer::new();
        generate_compile_commands(
            &mut path_transformer,
            &f.bins[0],
            &parsed_args,
            f.tempdir.path(),
            &[],
            CCompilerKind::Gcc,
            false,
            language_to_gcc_arg,
        )
        .unwrap()
        .1
    };
    with_var("SCCACHE_CACHE_MULTIARCH", Some("1"), || {
        assert!(
            dist_command(stringvec!["-arch", "arm64", "-c", "foo.c", "-o", "foo.o"]).is_some()
        );
        assert!(
            dist_command(stringvec![
                "-arch", "x86_64", "-arch", "x86_64", "-c", "foo.c", "-o", "foo.o"
            ])
            .is_some()
        );
        assert!(
            dist_command(stringvec![
                "-arch", "x86_64", "-arch", "arm64", "-c", "foo.c", "-o", "foo.o"
            ])
            .is_none()
        );
    });
}

#[test]
fn test_compile_simple_verbose_long() {
    let creator = new_creator();
    let f = TestFixture::new();
    let parsed_args = ParsedArguments {
        input: "foo.c".into(),
        double_dash_input: false,
        language: Language::C,
        compilation_flag: "-c".into(),
        depfile: None,
        outputs: vec![(
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false,
            },
        )]
        .into_iter()
        .collect(),
        dependency_args: vec![],
        preprocessor_args: vec![],
        common_args: vec!["--verbose".into()],
        arch_args: vec![],
        unhashed_args: vec![],
        extra_dist_files: vec![],
        extra_hash_files: vec![],
        uses_external_assembler: false,
        msvc_show_includes: false,
        profile_generate: false,
        color_mode: ColorMode::Auto,
        suppress_rewrite_includes_only: false,
        too_hard_for_preprocessor_cache_mode: None,
    };
    let runtime = single_threaded_runtime();
    let storage = MockStorage::new(None, false);
    let storage: std::sync::Arc<MockStorage> = std::sync::Arc::new(storage);
    let service = server::SccacheService::mock_with_storage(storage, runtime.handle().clone());
    let compiler = &f.bins[0];
    // Compiler invocation.
    next_command(&creator, Ok(MockChild::new(exit_status(0), "", "")));
    let mut path_transformer = dist::PathTransformer::new();
    let (command, dist_command, cacheable) = generate_compile_commands(
        &mut path_transformer,
        compiler,
        &parsed_args,
        f.tempdir.path(),
        &[],
        CCompilerKind::Gcc,
        false,
        language_to_gcc_arg,
    )
    .unwrap();
    // --verbose should never generate a dist_command
    assert!(dist_command.is_none());
    let _ = command.execute(&service, &creator).wait();
    assert_eq!(Cacheable::Yes, cacheable);
    // Ensure that we ran all processes.
    assert_eq!(0, creator.lock().unwrap().children.len());
}

#[test]
fn test_compile_double_dash_input() {
    let args = stringvec!["-c", "-o", "foo.o", "--", "foo.c"];
    let parsed_args = match parse_arguments_clang(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    let f = TestFixture::new();
    let compiler = &f.bins[0];
    let mut path_transformer = dist::PathTransformer::new();
    let (command, _, _) = generate_compile_commands(
        &mut path_transformer,
        compiler,
        &parsed_args,
        f.tempdir.path(),
        &[],
        CCompilerKind::Clang,
        false,
        language_to_gcc_arg,
    )
    .unwrap();
    let expected_args = ovec![
        "-x",
        "c",
        "-c",
        "-o",
        "foo.o",
        "-fdiagnostics-color=always",
        "--",
        "foo.c"
    ];
    assert_eq!(command.get_arguments(), expected_args);
}

#[test]
fn test_parse_arguments_plusplus() {
    let args = stringvec!["-c", "foo.c", "-o", "foo.o"];
    let ParsedArguments {
        input,
        language,
        compilation_flag,
        outputs,
        preprocessor_args,
        msvc_show_includes,
        common_args,
        ..
    } = match parse_arguments_(args, true) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(Some("foo.c"), input.to_str());
    assert_eq!(Language::Cxx, language);
    assert_eq!(Some("-c"), compilation_flag.to_str());
    assert_map_contains!(
        outputs,
        (
            "obj",
            ArtifactDescriptor {
                path: "foo.o".into(),
                optional: false
            }
        )
    );
    assert!(preprocessor_args.is_empty());
    assert!(common_args.is_empty());
    assert!(!msvc_show_includes);
}

#[test]
fn test_pch_explicit() {
    let args = stringvec!["-c", "-x", "c++-header", "pch.h", "-o", "pch.pch"];
    let parsed_args = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    let mut cmd = MockCommand {
        child: None,
        args: vec![],
    };
    preprocess_cmd(
        &mut cmd,
        &parsed_args,
        &parsed_args.arch_args,
        Path::new(""),
        &[],
        true,
        CCompilerKind::Gcc,
        true,
        vec![],
        language_to_gcc_arg,
    );
    assert!(cmd.args.contains(&"-x".into()) && cmd.args.contains(&"c++-header".into()));
}

#[test]
fn test_pch_implicit() {
    let args = stringvec!["-c", "pch.hpp", "-o", "pch.pch"];
    let parsed_args = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    let mut cmd = MockCommand {
        child: None,
        args: vec![],
    };
    preprocess_cmd(
        &mut cmd,
        &parsed_args,
        &parsed_args.arch_args,
        Path::new(""),
        &[],
        true,
        CCompilerKind::Gcc,
        true,
        vec![],
        language_to_gcc_arg,
    );
    assert!(cmd.args.contains(&"-x".into()) && cmd.args.contains(&"c++-header".into()));
}

#[test]
fn test_pch_generic() {
    let args = stringvec!["-c", "pch.h", "-o", "pch.pch"];
    let parsed_args = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    let mut cmd = MockCommand {
        child: None,
        args: vec![],
    };
    preprocess_cmd(
        &mut cmd,
        &parsed_args,
        &parsed_args.arch_args,
        Path::new(""),
        &[],
        true,
        CCompilerKind::Gcc,
        true,
        vec![],
        language_to_gcc_arg,
    );
    assert!(!cmd.args.contains(&"-x".into()));
}

#[test]
fn test_too_hard_for_preprocessor_cache_mode() {
    let args = stringvec!["-c", "foo.c", "-o", "foo.o"];
    let parsed_args = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert!(parsed_args.too_hard_for_preprocessor_cache_mode.is_none());

    let args = stringvec!["-c", "foo.c", "-o", "foo.o", "-Xpreprocessor", "-M"];
    let parsed_args = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(
        parsed_args.too_hard_for_preprocessor_cache_mode,
        Some("-Xpreprocessor".into())
    );

    let args = stringvec!["-c", "foo.c", "-o", "foo.o", r#"-Wp,-DFOO="something""#];
    let parsed_args = match parse_arguments_(args, false) {
        CompilerArguments::Ok(args) => args,
        o => panic!("Got unexpected parse result: {:?}", o),
    };
    assert_eq!(
        parsed_args.too_hard_for_preprocessor_cache_mode,
        Some("-Wp".into())
    );
}
