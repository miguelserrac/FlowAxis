#!/usr/bin/env node
// Sets the application version in every manifest.
//   node scripts/set-version.mjs 1.2.3      (a leading "v" is accepted)
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const version = (process.argv[2] ?? "").replace(/^refs\/tags\//, "").replace(/^v/, "");
if (!/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(version)) {
  console.error("Usage: node scripts/set-version.mjs <major.minor.patch>");
  process.exit(1);
}

const edit = (file, change) => {
  const path = join(root, file);
  const before = readFileSync(path, "utf8");
  const after = change(before);
  writeFileSync(path, after);
  console.log(`${before === after ? "unchanged" : "updated  "} ${file}`);
};
const firstJsonVersion = (s) => s.replace(/"version": "[^"]*"/, `"version": "${version}"`);
const firstTomlVersion = (s) => s.replace(/^version = "[^"]*"$/m, `version = "${version}"`);

edit("package.json", firstJsonVersion);
edit("frontend/package.json", firstJsonVersion);
edit("src-tauri/tauri.conf.json", firstJsonVersion);
edit("Cargo.toml", firstTomlVersion);
edit("src-tauri/Cargo.toml", firstTomlVersion);
edit("Cargo.lock", (s) =>
  s.replace(/(name = "flowaxis(?:-core|-mcp)?"\nversion = )"[^"]*"/g, `$1"${version}"`),
);
for (const lock of ["package-lock.json", "frontend/package-lock.json"]) {
  // The project version appears twice at the top of the file.
  edit(lock, (s) => firstJsonVersion(s).replace(/("packages": \{\s*"": \{[^{}]*?"version": )"[^"]*"/, `$1"${version}"`));
}
console.log(`Version set to ${version}`);
