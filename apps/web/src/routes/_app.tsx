import type { User } from "@flux/contracts";

import { createFileRoute, Outlet, redirect } from "@tanstack/react-router";

import { AppSidebar } from "~/components/app-sidebar";
import { ModeToggle } from "~/components/mode-toggle";
import { SidebarProvider, SidebarInset, SidebarTrigger } from "~/components/ui/sidebar";
import { Tooltip, TooltipContent, TooltipTrigger } from "~/components/ui/tooltip";
import { UserAvatar } from "~/components/user-avatar";
import { authClient } from "~/lib/auth-client";

export const Route = createFileRoute("/_app")({
  component: RouteComponent,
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

    return { user: session.data.user as User };
  },
});

function RouteComponent() {
  const { user } = Route.useRouteContext();

  return (
    <SidebarProvider>
      <AppSidebar variant="inset" collapsible="icon" user={user} />
      <SidebarInset>
        <header className="mb-5 flex h-10 shrink-0 items-center gap-2 transition-[width,height] ease-linear group-has-data-[collapsible=icon]/sidebar-wrapper:h-12">
          <div className="flex w-full justify-between px-4">
            <div className="flex items-center gap-2">
              <Tooltip>
                <TooltipTrigger className="-ml-1" render={<SidebarTrigger />} />
                <TooltipContent>Toggle sidebar</TooltipContent>
              </Tooltip>
            </div>
            <div className="flex items-center gap-2">
              <ModeToggle />
              <UserAvatar user={user} />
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
