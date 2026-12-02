{
  description = "Agenda: a desktop planner for students";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in {
      # Development shell only; releases are built by GitHub Actions.
      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          nativeBuildInputs = with pkgs; [
            rustc cargo clippy rustfmt rust-analyzer
            cargo-tauri nodejs pkg-config sqlite
          ];
          buildInputs = with pkgs; [
            webkitgtk_4_1 libsoup_3 gtk3 glib openssl librsvg libayatana-appindicator
            gsettings-desktop-schemas
          ];
          # The tray icon loads the appindicator library at run time.
          LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath [ pkgs.libayatana-appindicator ];
          # WebKitGTK's DMA-BUF renderer shows a blank window on some Wayland setups.
          WEBKIT_DISABLE_DMABUF_RENDERER = "1";
          RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
          # mkShell adds "-rpath $out/lib"; a space in the checkout path splits it and breaks
          # linking, and a dev shell has nothing in $out anyway, so drop it.
          # The GTK and desktop GSettings schemas keep native file dialogs from aborting.
          shellHook = ''
            export NIX_LDFLAGS="''${NIX_LDFLAGS//-rpath $out\/lib/}"
            export XDG_DATA_DIRS="${pkgs.gsettings-desktop-schemas}/share/gsettings-schemas/${pkgs.gsettings-desktop-schemas.name}:${pkgs.gtk3}/share/gsettings-schemas/${pkgs.gtk3.name}:''${XDG_DATA_DIRS:-}"
          '';
        };
      });
    };
}
