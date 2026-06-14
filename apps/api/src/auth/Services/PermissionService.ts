import type { User } from "@flux/contracts";
import type { Permission } from "@flux/contracts/permissions";

import * as Context from "effect/Context";
import * as Effect from "effect/Effect";

export interface PermissionServiceShape {
  readonly list: (user: User) => Effect.Effect<ReadonlySet<Permission>>;
  readonly hasAnyPermission: (
    user: User,
    requiredPermissions: ReadonlyArray<Permission>,
  ) => Effect.Effect<boolean>;
}

export class PermissionService extends Context.Service<PermissionService, PermissionServiceShape>()(
  "@flux/api/auth/Services/PermissionService",
) {}
