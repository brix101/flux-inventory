import { UserInfo } from "@flux/contracts";
import { Unauthorized } from "@flux/contracts/middleware";
import { betterAuth } from "better-auth";
import { drizzleAdapter } from "better-auth/adapters/drizzle";
import { admin as adminPlugin, organization } from "better-auth/plugins";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as Redacted from "effect/Redacted";
import * as Schema from "effect/Schema";
import { HttpEffect } from "effect/unstable/http";

import { ApiConfig } from "../../config.ts";
import { DatabaseService } from "../../database/Services/DatabaseService.ts";
import { AuthService, type AuthServiceShape } from "../Services/AuthService.ts";

const makeAuthService = Effect.gen(function* () {
  const config = yield* ApiConfig;
  const db = yield* DatabaseService;

  const auth = betterAuth({
    database: drizzleAdapter(db.client, {
      provider: "pg",
      usePlural: true,
    }),
    trustedOrigins: config.trustedOrigins,
    secret: Redacted.value(config.betterAuthSecret),
    baseURL: config.betterAuthUrl,
    emailAndPassword: {
      enabled: true,
      disableSignUp: true,
      sendResetPassword: async ({ user: { email }, url, token }) => {
        const parsed = new URL(url);
        const baseUrl = parsed.origin;

        const resetLink = `${baseUrl}/reset-password?token=${token}`;

        console.log({
          to: email,
          subject: "Reset your password",
          text: `Click the link to reset your password: ${resetLink}`,
        });
        console.log(resetLink);
      },
    },
    plugins: [adminPlugin(), organization()],
    advanced: {
      ipAddress: {
        ipAddressHeaders: ["CF-Connecting-IP"],
      },
    },
  });

  const handler = HttpEffect.fromWebHandler(auth.handler);

  const getSession = Effect.fn("auth.getSession")(function* (headers: Headers) {
    const result = yield* Effect.tryPromise({
      try: () => auth.api.getSession({ headers }),
      catch: () => new Unauthorized({ message: "Unauthorized" }),
    });

    if (!result) return Option.none();

    return yield* Schema.decodeUnknownEffect(Schema.toType(UserInfo))(result).pipe(
      Effect.map(Option.some),
      Effect.catchTags({
        SchemaError: (error) =>
          Effect.gen(function* () {
            yield* Effect.logError(`Failed to decode session: ${error.message}`);
            return Option.none();
          }),
      }),
    );
  });

  return {
    handler,
    getSession,
  } satisfies AuthServiceShape;
});

export const AuthServiceLive = Layer.effect(AuthService, makeAuthService);
