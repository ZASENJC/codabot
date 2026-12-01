import { resolve } from "node:path";
import { readFile } from "@coda/file";
import { apiInventorySchema } from "../src/apiInventory.ts";

const root = resolve(import.meta.dirname, "../../..");
const inventoryPath = resolve(root, "packages/contracts/frontendApi.json");
const raw = await readFile(inventoryPath, "utf8");
const inventory = apiInventorySchema.parse(JSON.parse(raw));
console.log(`Validated ${inventory.routes.length} routes in packages/contracts/frontendApi.json`);
