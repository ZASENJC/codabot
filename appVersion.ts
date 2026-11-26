import packageJson from "./package.json";

export const appVersion = process.env.appVersion || packageJson.version;
