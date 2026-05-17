import { Api } from "@flux/contracts";
import { CurrentUser } from "@flux/contracts/middleware";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as HttpApiBuilder from "effect/unstable/httpapi/HttpApiBuilder";

import { CategoryServiceLive } from "./Layer/CategoryService.ts";
import { CategoryService } from "./Services/CategoryService.ts";

export const CategoryHttpLive = HttpApiBuilder.group(
  Api,
  "categories",
  Effect.fn(function* (handlers) {
    const services = yield* CategoryService;

    return handlers
      .handle("list", ({ query }) => CurrentUser.pipe(Effect.flatMap(() => services.list(query))))
      .handle("create", ({ payload }) =>
        CurrentUser.pipe(Effect.flatMap(({ user }) => services.create(user, payload))),
      );
  }),
).pipe(Layer.provide(CategoryServiceLive));
