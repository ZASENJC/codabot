import { loadSkillsFromDir, parseFrontmatter } from "@earendil-works/pi-coding-agent";
import { readFile } from "@coda/file";
import { dirname, relative, resolve, sep } from "node:path";
import { Router } from "express";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const router = Router();

export default router.get("/", async (req, res) => {
  const skillsDirectory = resolve(dirname(u.conf.path), "skills");
  const { skills } = loadSkillsFromDir({ dir: skillsDirectory, source: "user" });
  const items = await Promise.all(skills.map(async (skill) => {
    const { frontmatter } = parseFrontmatter(await readFile(skill.filePath, "utf8"));
    const metadata = frontmatter.metadata && typeof frontmatter.metadata === "object" && !Array.isArray(frontmatter.metadata)
      ? frontmatter.metadata as Record<string, unknown> : {};
    let repository = "";
    if (typeof metadata.repository === "string" && URL.canParse(metadata.repository)) {
      const url = new URL(metadata.repository);
      if (url.protocol === "https:" && !url.username && !url.password) repository = url.href;
    }
    return {
      name: skill.name,
      builtin: req.app.locals.builtinPlugins.skill.has(relative(skillsDirectory, skill.filePath).split(sep)[0]),
      version: typeof metadata.version === "string" ? metadata.version.trim() : "",
      displayName: typeof metadata.displayName === "string" && metadata.displayName.trim() ? metadata.displayName : skill.name,
      description: skill.description,
      author: typeof metadata.author === "string" ? metadata.author : "",
      repository,
      license: typeof metadata.license === "string" ? metadata.license : "",
      enabled: u.skillFile.isEnabled(skill.name),
    };
  }));
  res.json(success(items.sort((left, right) => left.name.localeCompare(right.name))));
});
