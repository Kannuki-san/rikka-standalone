use rikka_test_nix::FakeNix;

const SCRIPT: &str = r#"#!/bin/sh
for expression; do :; done
echo call >> FOLDER/calls
case "$*" in
  *"flake metadata"*) kind=metadata ;;
  *holdsNixpkgs*) kind=outline ;;
  *isProgram*) kind=packages ;;
  *isForeign*) kind=modules ;;
  *kernel.version*) kind=kernels ;;
  *kernel.drvPath*) kind=check-kernel ;;
  *) kind=check ;;
esac
if [ "$kind" = packages ]; then
  arguments=${expression##*narHash=}
  omitted=${arguments%%]*}
  names=${arguments#*]}
  case "$names" in *'"hopeless'*) echo "error: undefined variable" >&2; exit 1 ;; esac
  case "$names" in *'"odd'*)
    case "$omitted" in *license*) ;; *) echo "error: attribute 'odd' missing" >&2; exit 1 ;; esac ;;
  esac
  case "$names" in *'"typo'*)
    case "$omitted" in *maintainers*) ;; *) echo "error: attribute 'PlayerNameHere' missing" >&2; exit 1 ;; esac ;;
  esac
  printf '{'
  comma=
  for name in $names; do
    case "$name" in '"'*)
      printf '%s%s: {"pname": %s, "version": "1", "meta": {"description": "One"}}' "$comma" "$name" "$name"
      comma=, ;;
    esac
  done
  printf '}'
  exit
fi
[ -f "FOLDER/$kind" ] || { cat FOLDER/failure >&2; exit 1; }
cat "FOLDER/$kind"
"#;

pub(crate) struct Nix(FakeNix);

impl Nix {
    pub(crate) fn new() -> Self {
        Self(FakeNix::install(SCRIPT))
    }

    pub(crate) fn answers(&self, kind: &str, answer: &str) {
        self.0.write(kind, answer);
    }

    pub(crate) fn calls(&self) -> usize {
        self.0
            .read("calls")
            .map(|calls| calls.lines().count())
            .unwrap_or_default()
    }
}
