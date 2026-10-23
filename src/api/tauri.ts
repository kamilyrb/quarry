import { invoke } from "@tauri-apps/api/core";
import type { Api } from "./types";

export const tauriApi: Api = {
  getWorkspace: () => invoke("get_workspace"),
  upsertGroup: (group) => invoke("upsert_group", { group }),
  upsertConnection: (connection) => invoke("upsert_connection", { connection }),
};
