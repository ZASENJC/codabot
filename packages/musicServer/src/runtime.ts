import type { IdentitySession } from "@coda/identity/types";
import type { MediaModel } from "@coda/media/types";
import type { MusicIdentity } from "./identity";
import type { CloudModelCatalog } from "./modelCatalog";
import type { createMusicCatalog } from "./catalog";
export function createMusicRuntime(identity: MusicIdentity, modelCatalog: CloudModelCatalog, musicCatalog: ReturnType<typeof createMusicCatalog>) {
  async function ordinaryModels(session: IdentitySession): Promise<MediaModel[]> {
    const entitlement = await identity.entitlement(session);
    return modelCatalog.media(session.profile.issuer, entitlement.modelIds, entitlement.modelMetadata).filter(model => model.protocol !== "newApiMusicAsync");
  }
  async function projection(session: IdentitySession) {
    const entitlement = await identity.entitlement(session);
    const existing = modelCatalog.media(session.profile.issuer, entitlement.modelIds, entitlement.modelMetadata);
    return musicCatalog.project(existing, null);
  }
  async function models(session: IdentitySession): Promise<MediaModel[]> { return (await projection(session)).models; }
  async function config(session: IdentitySession) { return (await projection(session)).config; }
  return { models, ordinaryModels, config };
}
