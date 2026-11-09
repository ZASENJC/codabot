import { createNodeConfig } from "@coda/nodes-scaffold";

export default createNodeConfig({
  name: "textNode",
  displayName: "文本",
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot",
  environments: ["desktop", "web"],
}, import.meta.url);
