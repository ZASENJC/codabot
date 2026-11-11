-- 同步领取：同一条反馈可能同时被入库后的同步与补同步选中，先把 syncState 原子地改成 syncing 并记下领取时间，抢到的一方才同步。
-- syncState 新增取值 syncing；超过领取时限仍为 syncing 的视为中途被终止，可重新领取。
ALTER TABLE reports ADD COLUMN syncClaimedAt INTEGER;
