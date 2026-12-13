{ pkgs, ... }:

{
  packages = [
    pkgs.sqlite
    pkgs.git
  ];

  languages.go.enable = true;
}
