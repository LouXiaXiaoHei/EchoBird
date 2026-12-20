#!/usr/bin/env node
// Automation helpers for this fork's upstream-sync release pipeline.
//
// `.github/workflows/sync-upstream.yml` merges edison7009/EchoBird@main into
// this fork. When the upstream changes contain anything beyond generated pulse
// data / docs, that workflow calls this script to compute the next fork preview
// version, bump the version files, write localized release notes and prepend
// CHANGELOG.md before committing and tagging. The Release workflow calls
// `finalize-manifest` once the installers are verified and the release is
// published — the manifest version flips only at that point, so installed apps
// never see a version whose assets are not downloadable yet.
//
// Usage:
//   node scripts/fork-release.mjs next-version <current> <upstream> [--taken v6.5.9-lxxh-preview.2,...]
//   node scripts/fork-release.mjs meaningful --base <sha> --head <sha>
//   node scripts/fork-release.mjs is-auto-resolvable <path>
//   node scripts/fork-release.mjs bump --version <v> --upstream-version <u> --base <sha> --head <sha> --published-version <pv> --published-date <pd>
//   node scripts/fork-release.mjs finalize-manifest --version <v>

import { execFileSync } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

export const UPSTREAM_REPO = 'edison7009/EchoBird';
export const UPSTREAM_BRANCH = 'main';
export const PACKAGE_FILE = 'package.json';
export const PACKAGE_LOCK_FILE = 'package-lock.json';
export const TAURI_CONF_FILE = 'src-tauri/tauri.conf.json';
export const MANIFEST_FILE = 'docs/api/version/index.json';
export const CHANGELOG_FILE = 'CHANGELOG.md';

// Paths whose changes never warrant a new installer on their own:
// - docs/pulse/*: news-feed caches refreshed by bots on BOTH sides every 2h
//   (the fork's own "Refresh Pulse Data" workflow writes the same files).
// - screenshots and READMEs: documentation only, not bundled into the app.
const IGNORED_PREFIXES = ['docs/pulse/', 'docs/screenshots/'];
const IGNORED_FILES = new Set(['README.md', 'README.zh-CN.md']);

export function isIgnoredPath(path) {
  return IGNORED_FILES.has(path) || IGNORED_PREFIXES.some((prefix) => path.startsWith(prefix));
}

// Conflicts in these files are safe to resolve automatically during the
// nightly merge by taking upstream's side:
// - docs/pulse/*: generated data, upstream's copy is at least as fresh, and
//   the fork's own refresh job regenerates it anyway.
// - docs/api/version/index.json: upstream rewrites its release notes there on
//   every upstream release. The bump step below overwrites the manifest with
//   generated fork notes and holds `.version` at the published fork version.
// Everything else (real source/workflow conflicts) still stops the sync and
// opens an issue for a human.
const AUTO_RESOLVABLE_PREFIXES = ['docs/pulse/'];
const AUTO_RESOLVABLE_FILES = new Set([MANIFEST_FILE]);

export function isAutoResolvable(path) {
  return AUTO_RESOLVABLE_FILES.has(path) || AUTO_RESOLVABLE_PREFIXES.some((prefix) => path.startsWith(prefix));
}

const FORK_SUFFIX = 'lxxh-preview';

/** Parse `x.y.z` or `x.y.z-prerelease` (leading `v` tolerated). */
export function parseVersion(raw) {
  const match = /^v?(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?$/.exec(String(raw).trim());
  if (!match) throw new Error(`Unsupported version: ${raw}`);
  return {
    major: Number(match[1]),
    minor: Number(match[2]),
    patch: Number(match[3]),
    prerelease: match[4] ?? null,
  };
}

function core(version) {
  return [version.major, version.minor, version.patch];
}

function compareCore(a, b) {
  for (let i = 0; i < 3; i += 1) {
    if (a[i] !== b[i]) return a[i] - b[i];
  }
  return 0;
}

function previewNumber(version) {
  if (version.prerelease === null) return null;
  const match = new RegExp(`^${FORK_SUFFIX}(?:\\.(\\d+))?$`).exec(version.prerelease);
  if (!match) return null;
  return Number(match[1] ?? 0);
}

/**
 * Compute the next fork version.
 *
 * Rules (see FORK.md):
 * - A fork version must always sort ABOVE the upstream release it is built
 *   from, otherwise users coming from the upstream app would never be offered
 *   the update. Upstream releases are plain `x.y.z`, and a pre-release suffix
 *   sorts BELOW the plain version, so when upstream catches up to the fork's
 *   core number we bump the core (patch + 1) and restart `-lxxh-preview.1`.
 * - While upstream is still behind the fork's core, only the preview counter
 *   moves: `-lxxh-preview.N` -> `-lxxh-preview.(N+1)`.
 * - A current plain numeric version (the documented macOS workaround) has no
 *   preview counter to advance, so the next build bumps the patch instead.
 */
export function nextVersion(currentRaw, upstreamRaw) {
  const current = parseVersion(currentRaw);
  const upstream = parseVersion(upstreamRaw);
  const currentCore = core(current);
  const upstreamCore = core(upstream);
  const currentPreview = previewNumber(current);

  if (currentPreview === null) {
    // Plain numeric current (the macOS workaround): bump the patch and start
    // a fresh preview counter so the new version still sorts above it.
    return `${current.major}.${current.minor}.${current.patch + 1}-${FORK_SUFFIX}.1`;
  }
  if (compareCore(upstreamCore, currentCore) >= 0) {
    // Upstream caught up with or passed the fork's core number: a pre-release
    // of the same core sorts below upstream's plain release, so move the core
    // above upstream and restart the preview counter.
    return `${upstreamCore[0]}.${upstreamCore[1]}.${upstreamCore[2] + 1}-${FORK_SUFFIX}.1`;
  }
  return `${current.major}.${current.minor}.${current.patch}-${FORK_SUFFIX}.${currentPreview + 1}`;
}

/** Like nextVersion, but skips tags that already exist on the remote. */
export function nextAvailableVersion(currentRaw, upstreamRaw, takenTags) {
  const taken = new Set(takenTags);
  let candidate = currentRaw;
  for (let i = 0; i < 50; i += 1) {
    const next = nextVersion(candidate, upstreamRaw);
    if (!taken.has(`v${next}`) && !taken.has(next)) return next;
    candidate = next;
  }
  throw new Error('Could not find an unused fork version after 50 attempts');
}

function git(args, options = {}) {
  return execFileSync('git', args, { encoding: 'utf8', maxBuffer: 128 * 1024 * 1024, ...options });
}

export function changedFiles(base, head) {
  return git(['diff', '--name-only', base, head])
    .split('\n')
    .map((line) => line.trim())
    .filter(Boolean);
}

/**
 * Upstream commits in base..head that touch at least one path that is not
 * ignored, newest first. Commits that only refresh pulse data are dropped so
 * the release notes and CHANGELOG describe real changes only.
 */
export function collectUpstreamCommits(base, head) {
  const raw = git(['log', '--format=%x1e%h%x1f%s', '--name-only', `${base}..${head}`]);
  const commits = [];
  for (const record of raw.split('\x1e')) {
    if (!record.trim()) continue;
    const [header, ...rest] = record.split('\n');
    const [short, subject] = header.split('\x1f');
    const files = rest.map((line) => line.trim()).filter(Boolean);
    if (!files.some((file) => !isIgnoredPath(file))) continue;
    commits.push({ short: short.trim(), subject: (subject ?? '').trim(), files });
  }
  return commits;
}

const TEMPLATES = {
  'zh-cn': {
    title: '同步上游 EchoBird 至 {up}',
    merge: `单向合并 \`${UPSTREAM_REPO}@${UPSTREAM_BRANCH}\` 的最新改动，并保留本仓库的 fork 特性。`,
    commits: '上游更新（{n} 个提交）：',
    installers: '安装包：Windows x64（NSIS）、macOS arm64 / x64（dmg）、Linux x64 / arm64（deb / rpm）。',
    mac: 'macOS 包未签名，首次打开若提示损坏，请执行：`xattr -dr com.apple.quarantine /Applications/EchoBird.app`',
  },
  'zh-tw': {
    title: '同步上游 EchoBird 至 {up}',
    merge: `單向合併 \`${UPSTREAM_REPO}@${UPSTREAM_BRANCH}\` 的最新改動，並保留本倉庫的 fork 特性。`,
    commits: '上游更新（{n} 個提交）：',
    installers: '安裝包：Windows x64（NSIS）、macOS arm64 / x64（dmg）、Linux x64 / arm64（deb / rpm）。',
    mac: 'macOS 套件未簽名，首次開啟若提示已損毀，請執行：`xattr -dr com.apple.quarantine /Applications/EchoBird.app`',
  },
  en: {
    title: 'Synced upstream EchoBird to {up}',
    merge: `One-way merged the latest changes from \`${UPSTREAM_REPO}@${UPSTREAM_BRANCH}\` while keeping this fork's features.`,
    commits: 'Upstream changes ({n} commits):',
    installers: 'Installers: Windows x64 (NSIS), macOS arm64 / x64 (dmg), Linux x64 / arm64 (deb / rpm).',
    mac: 'The macOS build is unsigned. If macOS reports the app is damaged, run: `xattr -dr com.apple.quarantine /Applications/EchoBird.app`',
  },
  ja: {
    title: '上流 EchoBird を {up} に同期',
    merge: `\`${UPSTREAM_REPO}@${UPSTREAM_BRANCH}\` の最新変更を一方向にマージし、この fork の機能を保持しました。`,
    commits: '上流の更新（{n} コミット）：',
    installers: 'インストーラー：Windows x64（NSIS）、macOS arm64 / x64（dmg）、Linux x64 / arm64（deb / rpm）。',
    mac: 'macOS ビルドは未署名です。初回起動で「壊れているため開けません」と表示された場合は次を実行してください：`xattr -dr com.apple.quarantine /Applications/EchoBird.app`',
  },
  ko: {
    title: '업스트림 EchoBird를 {up}(으)로 동기화',
    merge: `\`${UPSTREAM_REPO}@${UPSTREAM_BRANCH}\`의 최신 변경 사항을 단방향으로 병합하고 이 fork의 기능을 유지했습니다.`,
    commits: '업스트림 업데이트({n}개 커밋):',
    installers: '설치 프로그램: Windows x64(NSIS), macOS arm64 / x64(dmg), Linux x64 / arm64(deb / rpm).',
    mac: 'macOS 빌드는 서명되지 않았습니다. macOS에서 앱이 손상되었다고 표시되면 다음을 실행하세요: `xattr -dr com.apple.quarantine /Applications/EchoBird.app`',
  },
  es: {
    title: 'EchoBird upstream sincronizado a {up}',
    merge: `Se fusionaron en una sola dirección los últimos cambios de \`${UPSTREAM_REPO}@${UPSTREAM_BRANCH}\`, manteniendo las funciones de este fork.`,
    commits: 'Cambios upstream ({n} commits):',
    installers: 'Instaladores: Windows x64 (NSIS), macOS arm64 / x64 (dmg), Linux x64 / arm64 (deb / rpm).',
    mac: 'La compilación de macOS no está firmada. Si macOS indica que la aplicación está dañada, ejecuta: `xattr -dr com.apple.quarantine /Applications/EchoBird.app`',
  },
  fr: {
    title: 'EchoBird upstream synchronisé vers {up}',
    merge: `Fusion unidirectionnelle des dernières modifications de \`${UPSTREAM_REPO}@${UPSTREAM_BRANCH}\` tout en conservant les fonctionnalités de ce fork.`,
    commits: 'Mises à jour upstream ({n} commits) :',
    installers: 'Installateurs : Windows x64 (NSIS), macOS arm64 / x64 (dmg), Linux x64 / arm64 (deb / rpm).',
    mac: 'La version macOS n’est pas signée. Si macOS signale que l’application est endommagée, exécutez : `xattr -dr com.apple.quarantine /Applications/EchoBird.app`',
  },
  de: {
    title: 'EchoBird-Upstream auf {up} synchronisiert',
    merge: `Die neuesten Änderungen von \`${UPSTREAM_REPO}@${UPSTREAM_BRANCH}\` wurden einseitig zusammengeführt, die Funktionen dieses Forks bleiben erhalten.`,
    commits: 'Upstream-Änderungen ({n} Commits):',
    installers: 'Installationsprogramme: Windows x64 (NSIS), macOS arm64 / x64 (dmg), Linux x64 / arm64 (deb / rpm).',
    mac: 'Der macOS-Build ist nicht signiert. Wenn macOS meldet, dass die App beschädigt ist, führe aus: `xattr -dr com.apple.quarantine /Applications/EchoBird.app`',
  },
  pt: {
    title: 'EchoBird upstream sincronizado para {up}',
    merge: `As últimas alterações de \`${UPSTREAM_REPO}@${UPSTREAM_BRANCH}\` foram mescladas em mão única, mantendo os recursos deste fork.`,
    commits: 'Atualizações upstream ({n} commits):',
    installers: 'Instaladores: Windows x64 (NSIS), macOS arm64 / x64 (dmg), Linux x64 / arm64 (deb / rpm).',
    mac: 'A compilação para macOS não é assinada. Se o macOS informar que o aplicativo está danificado, execute: `xattr -dr com.apple.quarantine /Applications/EchoBird.app`',
  },
  ru: {
    title: 'EchoBird upstream синхронизирован до {up}',
    merge: `Последние изменения из \`${UPSTREAM_REPO}@${UPSTREAM_BRANCH}\` односторонне объединены с сохранением функций этого форка.`,
    commits: 'Обновления upstream ({n} коммитов):',
    installers: 'Установщики: Windows x64 (NSIS), macOS arm64 / x64 (dmg), Linux x64 / arm64 (deb / rpm).',
    mac: 'Сборка для macOS не подписана. Если macOS сообщает, что приложение повреждено, выполните: `xattr -dr com.apple.quarantine /Applications/EchoBird.app`',
  },
  vi: {
    title: 'Đã đồng bộ EchoBird upstream lên {up}',
    merge: `Đã hợp nhất một chiều các thay đổi mới nhất từ \`${UPSTREAM_REPO}@${UPSTREAM_BRANCH}\` và giữ nguyên các tính năng của fork này.`,
    commits: 'Cập nhật từ upstream ({n} commit):',
    installers: 'Bộ cài đặt: Windows x64 (NSIS), macOS arm64 / x64 (dmg), Linux x64 / arm64 (deb / rpm).',
    mac: 'Bản dựng macOS chưa được ký. Nếu macOS báo ứng dụng bị hỏng, hãy chạy: `xattr -dr com.apple.quarantine /Applications/EchoBird.app`',
  },
  tr: {
    title: 'EchoBird upstream {up} sürümüne senkronize edildi',
    merge: `\`${UPSTREAM_REPO}@${UPSTREAM_BRANCH}\` dalındaki en son değişiklikler, bu fork'un özellikleri korunarak tek yönlü birleştirildi.`,
    commits: 'Upstream güncellemeleri ({n} commit):',
    installers: 'Yükleyiciler: Windows x64 (NSIS), macOS arm64 / x64 (dmg), Linux x64 / arm64 (deb / rpm).',
    mac: 'macOS derlemesi imzasızdır. macOS uygulamanın bozuk olduğunu bildirirse şunu çalıştırın: `xattr -dr com.apple.quarantine /Applications/EchoBird.app`',
  },
};

export const NOTE_LANGUAGES = Object.keys(TEMPLATES);
const MAX_LISTED_COMMITS = 30;

function commitList(commits) {
  const lines = commits.slice(0, MAX_LISTED_COMMITS).map((commit) => `  - \`${commit.short}\` ${commit.subject}`);
  if (commits.length > MAX_LISTED_COMMITS) lines.push(`  - … (+${commits.length - MAX_LISTED_COMMITS})`);
  return lines.join('\n');
}

/** Localized release notes keyed by the manifest's language codes. */
export function generateReleaseNotes(upstreamVersion, commits) {
  const notes = {};
  for (const [lang, template] of Object.entries(TEMPLATES)) {
    const parts = [`### ${template.title.replace('{up}', upstreamVersion)}`, `- ${template.merge}`];
    if (commits.length > 0) {
      parts.push(`- ${template.commits.replace('{n}', String(commits.length))}`);
      parts.push(commitList(commits));
    }
    parts.push(`- ${template.installers}`);
    parts.push('');
    parts.push(template.mac);
    notes[lang] = parts.join('\n');
  }
  return notes;
}

export function formatDate(date) {
  return date.toISOString().slice(0, 10);
}

export function renderChangelogSection({ version, upstreamVersion, date, commits }) {
  const lines = [
    `## ${version} — ${date}`,
    '',
    `**自动同步上游 EchoBird ${upstreamVersion} 并发布预览版**`,
    '',
    `- 单向合并 \`${UPSTREAM_REPO}@${UPSTREAM_BRANCH}\` 的改动，保留本仓库的 fork 特性。`,
  ];
  if (commits.length > 0) {
    lines.push(`- 上游更新（${commits.length} 个提交）：`);
    for (const commit of commits.slice(0, MAX_LISTED_COMMITS)) {
      lines.push(`  - \`${commit.short}\` ${commit.subject}`);
    }
    if (commits.length > MAX_LISTED_COMMITS) lines.push(`  - …（其余 ${commits.length - MAX_LISTED_COMMITS} 个）`);
  }
  lines.push('');
  lines.push('安装包：Windows x64（NSIS）、macOS arm64 / x64（dmg）、Linux x64 / arm64（deb / rpm）。');
  lines.push('macOS 包未签名；首次打开若提示损坏，需执行 `xattr -dr com.apple.quarantine /Applications/EchoBird.app`。');
  return `${lines.join('\n')}\n`;
}

function readJson(path) {
  return JSON.parse(readFileSync(path, 'utf8'));
}

function writeJson(path, value) {
  writeFileSync(path, `${JSON.stringify(value, null, 2)}\n`);
}

function option(args, name, fallback = '') {
  const index = args.indexOf(name);
  return index === -1 ? fallback : args[index + 1] ?? fallback;
}

function bump(args) {
  const version = option(args, '--version');
  const upstreamVersion = option(args, '--upstream-version');
  const base = option(args, '--base');
  const head = option(args, '--head');
  const publishedVersion = option(args, '--published-version');
  const publishedDate = option(args, '--published-date');
  if (!version || !upstreamVersion || !base || !head) {
    throw new Error('bump requires --version, --upstream-version, --base and --head');
  }

  const date = formatDate(new Date());
  const commits = collectUpstreamCommits(base, head);
  const notes = generateReleaseNotes(upstreamVersion, commits);

  const packageJson = readJson(PACKAGE_FILE);
  packageJson.version = version;
  writeJson(PACKAGE_FILE, packageJson);

  const tauriConf = readJson(TAURI_CONF_FILE);
  tauriConf.version = version;
  writeJson(TAURI_CONF_FILE, tauriConf);

  const lock = readJson(PACKAGE_LOCK_FILE);
  lock.version = version;
  if (lock.packages && lock.packages['']) lock.packages[''].version = version;
  writeJson(PACKAGE_LOCK_FILE, lock);

  // The manifest keeps advertising the LAST PUBLISHED fork version until the
  // new release is public (the Release workflow's publish job flips it and
  // uploads index.json as an asset at the same moment). Only the notes are
  // refreshed here so the release body and changelog are ready.
  const manifest = readJson(MANIFEST_FILE);
  manifest.version = publishedVersion || manifest.version;
  if (publishedDate) manifest.releaseDate = publishedDate;
  manifest.releaseNotes = notes['zh-cn'];
  manifest.releaseNotesI18n = notes;
  writeJson(MANIFEST_FILE, manifest);

  const changelog = readFileSync(CHANGELOG_FILE, 'utf8');
  const section = renderChangelogSection({ version, upstreamVersion, date, commits });
  const marker = '\n## ';
  const at = changelog.indexOf(marker);
  if (at === -1) throw new Error('CHANGELOG.md has no existing "## <version>" section to prepend before');
  const updated = `${changelog.slice(0, at + 1)}${section}\n${changelog.slice(at + 1)}`;
  writeFileSync(CHANGELOG_FILE, updated);

  process.stdout.write(`Bumped to ${version} (upstream ${upstreamVersion}, ${commits.length} meaningful upstream commits)\n`);
}

function finalizeManifest(args) {
  const version = option(args, '--version');
  const date = option(args, '--date') || formatDate(new Date());
  if (!version) throw new Error('finalize-manifest requires --version');
  const manifest = readJson(MANIFEST_FILE);
  manifest.version = version;
  manifest.releaseDate = date;
  writeJson(MANIFEST_FILE, manifest);
  process.stdout.write(`Manifest version set to ${manifest.version} (${manifest.releaseDate})\n`);
}

function main(argv) {
  const [command, ...rest] = argv;
  switch (command) {
    case 'next-version': {
      const [current, upstream] = rest;
      const taken = option(rest, '--taken').split(',').map((tag) => tag.trim()).filter(Boolean);
      process.stdout.write(`${nextAvailableVersion(current, upstream, taken)}\n`);
      break;
    }
    case 'meaningful': {
      const files = changedFiles(option(rest, '--base'), option(rest, '--head'));
      process.stdout.write(`${files.some((file) => !isIgnoredPath(file))}`);
      break;
    }
    case 'is-auto-resolvable': {
      const target = rest[0] ?? '';
      process.exitCode = isAutoResolvable(target) ? 0 : 1;
      break;
    }
    case 'bump':
      bump(rest);
      break;
    case 'finalize-manifest':
      finalizeManifest(rest);
      break;
    default:
      throw new Error(`Unknown command: ${command ?? '(none)'}`);
  }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  main(process.argv.slice(2));
}
