import type { Permission } from "@flux/contracts/permissions";

import { Forbidden, UserInfo } from "@flux/contracts";
import * as Effect from "effect/Effect";

import { PermissionService } from "./Services/PermissionService.ts";

export const requirePermissions =
  (requiredPermissions: ReadonlyArray<Permission>) =>
  <R, E, A extends UserInfo>(self: Effect.Effect<A, E, R>) =>
    Effect.flatMap(self, (context) =>
      Effect.gen(function* () {
        const permissionService = yield* PermissionService;
        const user = context.user;

        const allowed = yield* permissionService.hasAnyPermission(user, requiredPermissions);

        if (!allowed) {
          return yield* new Forbidden({ message: "Forbidden" });
        }

        yield* Effect.logInfo(
          `[authorization] permission check passed user=${user.id} required=${requiredPermissions.join(",") || "none"}`,
        );

        return context;
      }),
    );
