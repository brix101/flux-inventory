import type { User } from "@flux/contracts";

import { Link } from "@tanstack/react-router";
import { ArrowLeftIcon, UsersIcon } from "lucide-react";
import * as React from "react";

import type { NavItem } from "~/types/nav";

import { NavMain } from "~/components/nav-main";
import { Avatar, AvatarFallback, AvatarImage } from "~/components/ui/avatar";
import { DropdownMenu, DropdownMenuTrigger } from "~/components/ui/dropdown-menu";
import {
  Sidebar,
  SidebarHeader,
  SidebarMenu,
  SidebarMenuItem,
  SidebarMenuButton,
  SidebarContent,
  SidebarFooter,
} from "~/components/ui/sidebar";

import { UserAvatar } from "./user-avatar";

export const navItems: Record<string, NavItem[]> = {
  admin: [
    {
      title: "Users",
      to: "/admin/users",
      icon: <UsersIcon />,
    },
  ],
};

interface AppSidebarProps extends React.ComponentProps<typeof Sidebar> {
  user: User;
}

export function AdminSidebar({ user, ...props }: AppSidebarProps) {
  return (
    <Sidebar {...props}>
      <SidebarHeader>
        <SidebarMenu>
          <SidebarMenuItem>
            <SidebarMenuButton size="lg" render={<Link to="/inventory" />}>
              <div className="text-sidebar-primary-foreground flex aspect-square size-8 items-center justify-center rounded-lg outline">
                <ArrowLeftIcon className="size-4" />
              </div>
              <div className="flex flex-col gap-0.5 leading-none">
                <span className="font-medium">Inventory</span>
              </div>
            </SidebarMenuButton>
          </SidebarMenuItem>
        </SidebarMenu>
      </SidebarHeader>
      <SidebarContent>
        <NavMain name="Settings" items={navItems.admin} />
      </SidebarContent>
      <SidebarFooter>
        <SidebarMenu>
          <SidebarMenuItem>
            <UserAvatar
              user={user}
              variant="full"
              render={
                <SidebarMenuButton
                  size={"lg"}
                  className="bg-muted aria-expanded:bg-sidebar-accent aria-expanded:text-sidebar-accent-foreground"
                />
              }
            />
          </SidebarMenuItem>
        </SidebarMenu>
      </SidebarFooter>
    </Sidebar>
  );
}
