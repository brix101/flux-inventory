import { Api } from "@flux/contracts";
import { CurrentUser } from "@flux/contracts/middleware";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as HttpApiBuilder from "effect/unstable/httpapi/HttpApiBuilder";

import { PermissionOverrideServiceLive } from "./Layer/PermissionOverrideService.ts";
import { PermissionOverrideService } from "./Services/PermissionOverrideService.ts";

export const PermissionHttpLive = HttpApiBuilder.group(
  Api,
  "permissions",
  Effect.fn(function* (handlers) {
    const services = yield* PermissionOverrideService;

    return handlers.handle("list", () => CurrentUser.pipe(Effect.flatMap(() => services.list())));
  }),
).pipe(Layer.provide(PermissionOverrideServiceLive));
