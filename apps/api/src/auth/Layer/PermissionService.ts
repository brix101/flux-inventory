import type { User, UserRole } from "@flux/contracts";

import { ROLE_PERMISSIONS, type Permission } from "@flux/contracts/permissions";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";

import { DatabaseService } from "../../database/Services/DatabaseService.ts";
import { PermissionService, type PermissionServiceShape } from "../Services/PermissionService.ts";

const toUserRole = (role: string | null | undefined): UserRole => {
  if (role === "user" || role === "admin") {
    return role;
  }

  return "user";
};

const makePermissionService = Effect.gen(function* () {
  const db = yield* DatabaseService;
  const cache = new Map<string, ReadonlySet<Permission>>();

  const list = Effect.fn("PermissionService.list")(function* (user: User) {
    const normalizedRole = toUserRole(user.role);
    const cacheKey = `${user.id}:${normalizedRole}`;
    const cached = cache.get(cacheKey);

    if (cached) {
      return cached;
    }

    const resolved = new Set<Permission>(ROLE_PERMISSIONS[normalizedRole]);

    type PermissionOverride = { readonly permission: string; readonly granted: boolean };
    const overrides = yield* db
      .use((client) =>
        client.query.permissions.findMany({
          where: (table, { eq }) => eq(table.userId, user.id),
          columns: { permission: true, granted: true },
        }),
      )
      .pipe(
        Effect.catch((error) =>
          Effect.gen(function* () {
            yield* Effect.logError(
              `[permission-test] failed to load overrides for user=${user.id}: ${error.message}`,
            );
            return [] as Array<PermissionOverride>;
          }),
        ),
      );

    console.log(overrides);

    for (const override of overrides) {
      const permission = override.permission as Permission;
      if (override.granted) {
        resolved.add(permission);
      } else {
        resolved.delete(permission);
      }
    }

    const readonlyResolved = resolved as ReadonlySet<Permission>;
    cache.set(cacheKey, readonlyResolved);
    return readonlyResolved;
  });

  const hasAnyPermission = Effect.fn("PermissionService.hasAnyPermission")(function* (
    user: User,
    requiredPermissions: ReadonlyArray<Permission>,
  ) {
    if (requiredPermissions.length === 0) {
      return true;
    }

    const resolved = yield* list(user);
    return requiredPermissions.some((permission) => resolved.has(permission));
  });

  return {
    resolvePermissions: list,
    hasAnyPermission,
  } satisfies PermissionServiceShape;
});

export const PermissionServiceLive = Layer.effect(PermissionService, makePermissionService);
