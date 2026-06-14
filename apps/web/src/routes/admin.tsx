import type { User } from "@flux/contracts";

import { Link, Outlet, createFileRoute, redirect } from "@tanstack/react-router";
import { ArrowLeftIcon, ShieldIcon } from "lucide-react";

import { AdminSidebar } from "~/components/admin-sidebar";
import { Button } from "~/components/ui/button";
import {
  Empty,
  EmptyContent,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from "~/components/ui/empty";
import { SidebarInset, SidebarProvider, SidebarTrigger } from "~/components/ui/sidebar";
import { Tooltip, TooltipContent, TooltipTrigger } from "~/components/ui/tooltip";
import { authClient } from "~/lib/auth-client";

export const Route = createFileRoute("/admin")({
  beforeLoad: async ({ location }) => {
    const session = await authClient.getSession();
    if (!session.data || !session.data.user) {
      throw redirect({
        to: "/login",
        search: {
          redirect: location.href != "/" ? location.href : undefined,
        },
      });
    }

    const user = session.data.user as User;

    if (user.role !== "admin") {
      throw new Error("Unauthorized");
    }

    // INFO: Redirect to /admin/users if the user is an admin and is trying to access the base /admin route
    if (location.pathname === "/admin" || location.pathname === "/admin/") {
      throw redirect({ to: "/admin/users", replace: true });
    }

    return { user };
  },
  component: RouteComponent,
  errorComponent: ErrorComponent,
});

function RouteComponent() {
  const { user } = Route.useRouteContext();
  return (
    <SidebarProvider>
      <AdminSidebar variant="inset" collapsible="icon" user={user} />
      <SidebarInset>
        <header className="mb-5 flex h-10 shrink-0 items-center gap-2 transition-[width,height] ease-linear group-has-data-[collapsible=icon]/sidebar-wrapper:h-12">
          <div className="flex w-full justify-between px-4">
            <div className="flex items-center gap-2">
              <Tooltip>
                <TooltipTrigger className="-ml-1" render={<SidebarTrigger />} />
                <TooltipContent>Toggle sidebar</TooltipContent>
              </Tooltip>
            </div>
          </div>
        </header>
        <div className="flex-1">
          <Outlet />
        </div>
      </SidebarInset>
    </SidebarProvider>
  );
}

function ErrorComponent() {
  return (
    <section className="flex h-screen items-center justify-center">
      <Empty>
        <EmptyHeader>
          <EmptyMedia variant="default">
            <ShieldIcon />
          </EmptyMedia>
          <EmptyTitle>Unauthorized</EmptyTitle>
          <EmptyDescription>
            You do not have permission to access the admin panel. Go back to inventory to continue
            managing your workspace.
          </EmptyDescription>
        </EmptyHeader>
        <EmptyContent className="flex-row justify-center gap-2">
          <Button render={<Link to="/inventory" />} nativeButton={false}>
            <ArrowLeftIcon />
            Back to Inventory
          </Button>
        </EmptyContent>
      </Empty>
    </section>
  );
}
