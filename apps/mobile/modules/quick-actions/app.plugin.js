const { copyFileSync } = require("node:fs");
const path = require("node:path");
const { IOSConfig, withXcodeProject } = require("expo/config-plugins");

module.exports = function withGrailAppShortcuts(config) {
  return withXcodeProject(config, (config) => {
    const projectName = config.modRequest.projectName;
    const filename = "GrailAppShortcuts.swift";
    const filepath = path.join(projectName, filename);

    copyFileSync(
      path.join(__dirname, "app-target", filename),
      path.join(config.modRequest.platformProjectRoot, filepath),
    );
    IOSConfig.XcodeUtils.addBuildSourceFileToGroup({
      filepath,
      groupName: projectName,
      project: config.modResults,
    });
    return config;
  });
};
