import { createNodeConfig } from "@coda/nodes-scaffold";

export default createNodeConfig({
  name: "frameAnalysisNode",
  displayName: "逐帧拉片",
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot",
  environments: ["desktop"],
}, import.meta.url);
