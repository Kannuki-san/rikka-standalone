{
  buildEnv,
  bashNonInteractive,
  bubblewrap,
  coreutils,
  diffutils,
  file,
  findutils,
  fontconfig,
  gawk,
  gnugrep,
  gnused,
  gnutar,
  gzip,
  jq,
  poppler-utils,
  python3,
  ripgrep,
  unzip,
  xz,
  zip,
}:

buildEnv {
  name = "rikka-sandbox";
  pathsToLink = [ "/bin" ];
  paths = [
    bashNonInteractive
    bubblewrap
    coreutils
    diffutils
    file
    findutils
    fontconfig
    gawk
    gnugrep
    gnused
    gnutar
    gzip
    jq
    poppler-utils
    ripgrep
    unzip
    xz
    zip
    (python3.withPackages (packages: [
      packages.matplotlib
      packages.numpy
      packages.openpyxl
      packages.pandas
      packages.pillow
      packages.pypdf
      packages.python-docx
      packages.python-pptx
      packages.reportlab
      packages.sympy
    ]))
  ];
}
