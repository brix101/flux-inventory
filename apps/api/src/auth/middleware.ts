import { Unauthorized } from "@flux/contracts";
import { AuthMiddleware, CurrentUser } from "@flux/contracts/middleware";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as Redacted from "effect/Redacted";

import { AuthService } from "./Services/AuthService.ts";

export const AuthMiddlewareLive = Layer.effect(
  AuthMiddleware,
  Effect.gen(function* () {
    const auth = yield* AuthService;

    return AuthMiddleware.of({
      cookie: Effect.fn(function* (httpEffect, { credential }) {
        const headers = new Headers({
          cookie: `better-auth.session_token=${Redacted.value(credential)}`,
        });

        const userInfo = yield* auth.getSession(headers).pipe(
          Effect.flatMap((session) =>
            Option.match(session, {
              onSome: Effect.succeed,
              onNone: () => Effect.fail(new Unauthorized({ message: "Unauthorized" })),
            }),
          ),
          Effect.withSpan("AuthMiddleware.cookie"),
        );

        return yield* Effect.provideService(httpEffect, CurrentUser, userInfo);
      }),
    });
  }),
);
