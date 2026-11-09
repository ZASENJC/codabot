import { createNodeConfig } from "@coda/nodes-scaffold";

export default createNodeConfig({
  name: "audioNode",
  displayName: "音频",
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot",
  environments: ["desktop", "web"],
}, import.meta.url);
