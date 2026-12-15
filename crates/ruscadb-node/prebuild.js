// Cargador de prebuilds N-API de RuscaDB (SPEC-0247).
'use strict';

const path = require('path');

function loadPrebuild(platform = process.platform, arch = process.arch) {
  // Prebuilds versionados por SO/arquitectura en prebuilds/<platform>-<arch>.
  return path.join(__dirname, 'prebuilds', `${platform}-${arch}`, 'ruscadb.node');
}

module.exports = { loadPrebuild };
