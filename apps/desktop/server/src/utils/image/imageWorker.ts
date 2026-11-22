import { parentPort, workerData } from "node:worker_threads";
import { resizeInProcess } from "./codec";

void resizeInProcess(workerData.input, workerData.mimeType, workerData.options)
  .then(result => parentPort!.postMessage({ type: "coda:imageResize", result }));
