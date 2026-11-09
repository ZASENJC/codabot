import { createNodeConfig } from "@coda/nodes-scaffold";

export default createNodeConfig({
  name: "audioGenerationNode",
  displayName: "音频生成",
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot",
  environments: ["desktop"],
}, import.meta.url);
