import { useQuery } from "@tanstack/react-query";
import { createFileRoute, Link } from "@tanstack/react-router";
import * as Schema from "effect/Schema";

import { authClient } from "~/lib/auth-client";

const searchSchema = Schema.Struct({
  limit: Schema.optionalKey(Schema.Number),
  page: Schema.optionalKey(Schema.Number),
});

export const Route = createFileRoute("/admin/users/")({
  validateSearch: Schema.toStandardSchemaV1(searchSchema),
  component: RouteComponent,
});

function RouteComponent() {
  const { limit = 80, page = 1 } = Route.useSearch();

  const { data } = useQuery({
    queryKey: ["admin", "users", limit, page],
    queryFn: async () => {
      const offset = (page - 1) * limit;

      const { data, error: apiError } = await authClient.admin.listUsers({
        query: {
          limit,
          offset,
        },
      });

      if (apiError || !data) {
        throw new Error(apiError?.message || "Failed to fetch users");
      }

      return data;
    },
  });

  return (
    <div>
      {data?.users.map((user) => (
        <Link
          key={user.id}
          to="/admin/users/$userId"
          params={{ userId: user.id }}
          className="block"
        >
          {user.name} ({user.email})
        </Link>
      ))}
    </div>
  );
}
