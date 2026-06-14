import { useQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";

import { authClient } from "~/lib/auth-client";

export const Route = createFileRoute("/admin/users/$userId")({
  component: RouteComponent,
});

function RouteComponent() {
  const { userId } = Route.useParams();

  const { data } = useQuery({
    queryKey: ["admin", "users", userId],
    queryFn: async () => {
      const { data, error: apiError } = await authClient.admin.listUsers({
        query: {
          filterField: "id",
          filterValue: userId,
          filterOperator: "eq",
          limit: 1,
        },
      });

      if (apiError || !data) {
        throw new Error(apiError?.message || "Failed to fetch user");
      }

      if (data.users.length === 0) {
        throw new Error("User not found");
      }

      return data.users[0];
    },
  });

  return (
    <div>
      <h1 className="text-2xl font-bold">{data?.name}</h1>
      <p className="text-muted-foreground">{data?.email}</p>
    </div>
  );
}
