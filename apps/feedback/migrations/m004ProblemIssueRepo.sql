-- 记录 issueNumber 所属的 GitHub 仓库（owner/name）；切换目标仓库后旧仓库编号不再复用，自动在新仓库新建 issue。
ALTER TABLE problems ADD COLUMN issueRepo TEXT;
