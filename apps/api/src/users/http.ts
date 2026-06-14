import { Api, UserPermissionList } from "@flux/contracts";
import { CurrentUser } from "@flux/contracts/middleware";
import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";
import * as HttpApiBuilder from "effect/unstable/httpapi/HttpApiBuilder";

import { PermissionService } from "../auth/Services/PermissionService.ts";

export const UserHttpLive = HttpApiBuilder.group(
  Api,
  "users",
  Effect.fn(function* (handlers) {
    const permissionService = yield* PermissionService;

    return handlers.handle("permissions", () =>
      CurrentUser.pipe(
        Effect.flatMap(({ user }) => permissionService.list(user)),
        Effect.map((permissions) => ({ items: Array.from(permissions) })),
        Effect.flatMap(Schema.decodeEffect(UserPermissionList)),
        Effect.catchTag("SchemaError", (error) => Effect.die(error)),
      ),
    );
  }),
);
