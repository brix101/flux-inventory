import type { PermissionList } from "@flux/contracts";

import * as Context from "effect/Context";
import * as Effect from "effect/Effect";

export interface PermissionOverrideServiceShape {
  readonly list: () => Effect.Effect<PermissionList>;
}

export class PermissionOverrideService extends Context.Service<
  PermissionOverrideService,
  PermissionOverrideServiceShape
>()("@flux/api/permissions/Services/PermissionOverrideService") {}
