//! Files that a program writes, such as `package-lock.json`, and the command that writes them again.

/// A lock file and who writes it.
pub(crate) struct Written {
    name: &'static str,
    pub(crate) program: &'static str,
    /// The file that people change.
    source: &'static str,
    /// What brings it up to date.
    pub(crate) command: &'static str,
    /// True if the program can read the marks of a conflict.
    reads_marks: bool,
    /// False if confq merges the entries. That was so from the start for the ones in YAML and for JSON with another ending.
    is_left: bool,
}

const FILES: [Written; 13] = [
    npm("package-lock.json"),
    npm("npm-shrinkwrap.json"),
    left(
        "packages.lock.json",
        "NuGet",
        "the project file",
        "dotnet restore --force-evaluate",
    ),
    left("Cargo.lock", "cargo", "Cargo.toml", "cargo update --workspace"),
    left("uv.lock", "uv", "pyproject.toml", "uv lock"),
    left("poetry.lock", "Poetry", "pyproject.toml", "poetry lock"),
    // confq joins its entries, as pnpm itself does
    Written {
        reads_marks: true,
        ..joined("pnpm-lock.yaml", "pnpm", "package.json", "pnpm install")
    },
    joined("composer.lock", "Composer", "composer.json", "composer update --lock"),
    joined("Pipfile.lock", "Pipenv", "Pipfile", "pipenv lock"),
    joined("flake.lock", "Nix", "flake.nix", "nix flake lock"),
    joined("Podfile.lock", "CocoaPods", "Podfile", "pod install"),
    joined("pubspec.lock", "Dart", "pubspec.yaml", "dart pub get"),
    joined("Chart.lock", "Helm", "Chart.yaml", "helm dependency update"),
];

const fn npm(name: &'static str) -> Written {
    Written {
        reads_marks: true,
        ..left(name, "npm", "package.json", "npm install")
    }
}

const fn left(name: &'static str, program: &'static str, source: &'static str, command: &'static str) -> Written {
    Written {
        name,
        program,
        source,
        command,
        reads_marks: false,
        is_left: true,
    }
}

const fn joined(name: &'static str, program: &'static str, source: &'static str, command: &'static str) -> Written {
    Written {
        is_left: false,
        ..left(name, program, source, command)
    }
}

impl Written {
    pub(crate) fn of(name: &str) -> Option<&'static Written> {
        let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
        FILES.iter().find(|file| file.name == name)
    }

    /// True if confq does not merge it.
    pub(crate) fn is_left(&self) -> bool {
        self.is_left
    }

    /// What to do if a conflict is left in it.
    pub(crate) fn way_out(&self) -> String {
        let Written {
            name,
            program,
            source,
            command,
            ..
        } = self;
        let first = if self.reads_marks {
            String::new()
        } else {
            format!("git checkout --ours {name} && ")
        };
        format!("{program} writes this file, so finish {source} first, then: {first}{command}")
    }
}
