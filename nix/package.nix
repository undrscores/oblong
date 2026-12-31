# oblong as a Nix package. `commit` is what `oblong --version` says it was made from.
{
  lib,
  rustPlatform,
  pkg-config,
  makeBinaryWrapper,
  fontconfig,
  libxkbcommon,
  pam,
  commit ? null,
}:
rustPlatform.buildRustPackage {
  pname = "oblong";
  version = (lib.importTOML ../Cargo.toml).package.version;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.lock
      ../Cargo.toml
      ../binds.kdl
      ../config.def.kdl
      ../data
      ../lang
      ../src
      ../theme.kdl
    ];
  };
  cargoLock.lockFile = ../Cargo.lock;
  env = lib.optionalAttrs (commit != null) { OBLONG_COMMIT = commit; };

  nativeBuildInputs = [
    makeBinaryWrapper
    pkg-config
  ];
  buildInputs = [
    libxkbcommon
    pam
  ];

  postInstall = ''
    install -Dm644 -t $out/share/oblong binds.kdl config.def.kdl theme.kdl
    install -Dm644 -t $out/share/applications data/*.desktop
    install -Dm644 -t $out/share/icons/hicolor/scalable/apps data/oblong.svg
  '';
  # `fc-match` says which font is the system's.
  postFixup = ''
    wrapProgram $out/bin/oblong --suffix PATH : ${lib.makeBinPath [ fontconfig.bin ]}
  '';

  doInstallCheck = true;
  installCheckPhase = ''
    runHook preInstallCheck
    $out/bin/oblong --version
    $out/bin/oblong -t -c $out/share/oblong/config.def.kdl
    runHook postInstallCheck
  '';

  meta = {
    description = "Desktop shell for the uwc Wayland compositor, made of rectangles";
    homepage = "https://github.com/undrscores/oblong";
    license = lib.licenses.mit;
    mainProgram = "oblong";
    platforms = lib.platforms.linux;
  };
}
