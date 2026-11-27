'use strict';
const defaults = require('../m1/release-repo.json');
const REPO_PART = /^[A-Za-z0-9._-]{1,100}$/;
const validPart = value => typeof value === 'string' && REPO_PART.test(value) && value !== '.' && value !== '..';

function resolveReleaseRepo(env = process.env, pkg = null) {
  let owner = null, repo = null;
  const override = typeof env?.QUOTADOCK_RELEASE_REPO === 'string' ? env.QUOTADOCK_RELEASE_REPO.trim() : '';
  if (override) {
    const parts = override.split('/');
    if (parts.length === 2 && validPart(parts[0]) && validPart(parts[1])) {
      [owner, repo] = parts;
    }
  }
  if (!owner || !repo) {
    let publish = pkg?.build?.publish;
    if (!publish) {
      try { publish = require('../../package.json')?.build?.publish; } catch { /* packaged fallback */ }
    }
    const gh = Array.isArray(publish) ? publish.find(item => item && item.provider === 'github' && typeof item.owner === 'string' && typeof item.repo === 'string') : null;
    if (gh && validPart(gh.owner) && validPart(gh.repo)) {
      owner = gh.owner;
      repo = gh.repo;
    }
  }
  if (!owner || !repo) {
    owner = defaults.owner;
    repo = defaults.repo;
  }
  const slug = `${owner}/${repo}`;
  return Object.freeze({
    owner,
    repo,
    slug,
    releasesBase: `https://github.com/${slug}/releases/`,
    releasesTagBase: `https://github.com/${slug}/releases/tag/v`,
    assetPath: `/${slug}/releases/download/`,
    latestApiUrl: `https://api.github.com/repos/${slug}/releases/latest`,
    tauriFeedUrl: `https://github.com/${slug}/releases/latest/download/latest-tauri.json`,
  });
}

module.exports = { resolveReleaseRepo };
