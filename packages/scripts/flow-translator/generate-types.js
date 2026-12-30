#!/usr/bin/env node
/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

const fsPromises = require('fs/promises');
const monorepoPackage = require('../../../package.json');
const path = require('path');
const translate = require('flow-api-translator');
const utils = require('./flow-module-utils');
const yargs = require('yargs/yargs');

async function generateTypes(inputDir, outputDir, rootDir) {
  const rootPath = rootDir ?? path.resolve(inputDir, '../');
  const flowModules = await utils.findFlowModules(inputDir, rootPath);

  await fsPromises.mkdir(outputDir, { recursive: true });
  let dirents = await fsPromises.readdir(inputDir, { withFileTypes: true });

  const jsFlowFiles = dirents
    .filter((dirent) => dirent.name.endsWith('.js.flow'))
    .map((dirent) => dirent.name.replace(/\.js\.flow$/, '.js'));

  const dTsFiles = dirents
    .filter((dirent) => dirent.name.endsWith('.d.ts'))
    .map((dirent) => dirent.name);

  dirents = dirents.filter((dirents) => !jsFlowFiles.includes(dirents.name));

  for (const dirent of dirents) {
    const inputFullPath = path.join(inputDir, dirent.name);
    const outputFullPath = path
      .join(outputDir, dirent.name)
      .replace(/\.js\.flow$/, '.js');
    if (dirent.isDirectory()) {
      if (dirent.name !== '__tests__') {
        await generateTypes(inputFullPath, outputFullPath, rootPath);
      }
    } else {
      // // dirent is a file
      if (dirent.name.endsWith('.d.ts')) {
        const fileContents = await fsPromises.readFile(inputFullPath, 'utf8');
        await fsPromises.writeFile(
          path.join(outputDir, dirent.name),
          fileContents,
        );
      }

      if (dirent.name.endsWith('.js') || dirent.name.endsWith('.js.flow')) {
        try {
          let fileContents = await fsPromises.readFile(inputFullPath, 'utf8');
          fileContents = preprocessFileContents(fileContents);
          let outputFlowContents = await translate.translateFlowToFlowDef(
            // Workaround for making the script work on Windows
            fileContents.replace(/\r\n/g, '\n'),
            monorepoPackage.prettier,
          );

          if (outputFlowContents.includes('__monkey_patch__')) {
            const lines = outputFlowContents.split('\n');
            const line = lines.find((line) =>
              line.includes('__monkey_patch__'),
            );
            const startIndex = lines.indexOf(line);
            const endIndex = startIndex + 4;

            outputFlowContents = lines
              .slice(0, startIndex)
              .concat(lines.slice(endIndex))
              .join('\n');
          }

          const tsOutputName = dirent.name
            .replace(/\.js$/, '.d.ts')
            .replace(/\.js\.flow$/, '.d.ts');

          await fsPromises.writeFile(
            `${outputFullPath}.flow`,
            utils.patchFlowModulePaths(
              outputFullPath,
              outputFlowContents,
              flowModules,
            ),
          );

          if (dTsFiles.includes(tsOutputName)) {
            continue;
          }

          const outputTSContents = await translate.translateFlowDefToTSDef(
            outputFlowContents
              .replace(/\$ReadOnlyMap/g, 'ReadonlyMap')
              .replace(/\$ReadOnlySet/g, 'ReadonlySet'),
            monorepoPackage.prettier,
          );

          // TypeScript Prefers `NodePath` unlike `NodePath<>` in Flow
          // `flow-api-translator` doesn't handle this case yet.
          let tsContents = postProcessTSOutput(outputTSContents);
          if (tsOutputName === 'StyleXCSSTypes.d.ts') {
            tsContents = keepLiterals(tsContents);
          }

          await fsPromises.writeFile(
            outputFullPath.replace(/\.js$/, '.d.ts'),
            tsContents,
          );
        } catch (err) {
          console.log(`Failed to process file: ${inputFullPath}`);
          throw err;
        }
      }
    }
  }
}

// Changes to files before they are processed by `flow-api-translator`
// to patch the bugs in the translator
function preprocessFileContents(inputCode) {
  // `flow-api-translator` doesn't handle Flow comments correctly
  while (inputCode.includes('/*::')) {
    const startIndex = inputCode.indexOf('/*::');
    const endIndex = inputCode.indexOf('*/', startIndex);

    const comment = inputCode.substring(startIndex, endIndex + 2);
    const replacement = comment.substring(4, comment.length - 2);

    inputCode = inputCode.replace(comment, replacement);
  }
  return inputCode;
}

function postProcessTSOutput(outputCode) {
  const result = outputCode.replace(/<>/g, '');

  return result;
}

// A union with `string` loses its literals in TypeScript, and editors stop
// suggesting them. `string & {}` accepts the same values and keeps them.
function keepLiterals(outputCode) {
  const lines = outputCode.split('\n').map((line) =>
    line
      .split(' ')
      .map((word, i, words) => {
        const isMember = words[i - 1] === '|' || words[i - 1] === '=';
        if (isMember && word === 'string') return 'AnyString';
        if (isMember && word === 'string;') return 'AnyString;';
        return word;
      })
      .join(' '),
  );

  return [...lines, 'type AnyString = string & {};', ''].join('\n');
}

const args = yargs(process.argv)
  .option('inputDir', {
    alias: 'i',
    type: 'string',
  })
  .option('outputDir', {
    alias: 'o',
    type: 'string',
  }).argv;

const inputDir = path.join(process.cwd(), args.inputDir);
const outputDir = path.join(process.cwd(), args.outputDir);
generateTypes(inputDir, outputDir)
  .then(() => {
    console.log('Successfully generated type definitions');
  })
  .catch((err) => {
    console.error(err);
    process.exit(1);
  });
