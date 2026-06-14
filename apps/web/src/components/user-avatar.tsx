import type { ComponentRenderFn, HTMLProps, MenuTriggerState } from "@base-ui/react";
import type { User } from "@flux/contracts";

import { Link, useNavigate } from "@tanstack/react-router";
import { EllipsisVerticalIcon, LogOutIcon, ShieldIcon, UserIcon } from "lucide-react";

import { Avatar, AvatarFallback, AvatarImage } from "~/components/ui/avatar";
import { Button } from "~/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "~/components/ui/dropdown-menu";
import { authClient } from "~/lib/auth-client";

interface UserDropdownProps {
  user: User;
  variant?: "avatar" | "full";
  render?:
    | React.ReactElement<unknown, string | React.JSXElementConstructor<any>>
    | ComponentRenderFn<HTMLProps, MenuTriggerState>;
}

export function UserAvatar({ user, variant = "avatar", render }: UserDropdownProps) {
  const navigate = useNavigate();

  const signOutFn = async () => {
    const res = await authClient.signOut();
    if (res.data?.success) {
      navigate({ to: "/login" });
    }
  };

  const initials = user.name
    .split(" ")
    .map((part) => part[0])
    .join("")
    .toUpperCase();

  const isFull = variant === "full";

  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          render ?? (
            <Button
              size="icon-sm"
              className="bg-border aria-expanded:text-sidebar-accent-foreground aria-expanded:bg-sidebar-accent"
            />
          )
        }
      >
        {!isFull ? (
          <Avatar size="sm">
            <AvatarImage className="rounded-sm" src={user.image ?? ""} alt={user.name} />
            <AvatarFallback className="text-foreground rounded-sm">{initials}</AvatarFallback>
          </Avatar>
        ) : (
          <>
            <Avatar className="h-8 w-8 rounded-lg">
              <AvatarImage src={user.image ?? ""} alt={user.name} />
              <AvatarFallback className="rounded-lg">{initials}</AvatarFallback>
            </Avatar>
            <div className="grid flex-1 text-left text-sm leading-tight">
              <span className="truncate font-medium">{user.name}</span>
              <span className="text-muted-foreground truncate text-xs">{user.email}</span>
            </div>
            <EllipsisVerticalIcon className="ml-auto size-4" />
          </>
        )}
      </DropdownMenuTrigger>
      <DropdownMenuContent
        className="min-w-56 rounded-lg"
        side={isFull ? "right" : "bottom"}
        align="end"
        sideOffset={4}
      >
        <DropdownMenuGroup>
          <DropdownMenuLabel className="p-0 font-normal">
            <div className="flex items-center gap-2 px-1 py-1.5 text-left text-sm">
              <Avatar>
                <AvatarImage src={user.image ?? ""} alt={user.name} />
                <AvatarFallback>{initials}</AvatarFallback>
              </Avatar>
              <div className="grid flex-1 text-left text-sm leading-tight">
                <span className="truncate font-medium">{user.name}</span>
                <span className="truncate text-xs">{user.email}</span>
              </div>
            </div>
          </DropdownMenuLabel>
        </DropdownMenuGroup>
        <DropdownMenuSeparator />

        <DropdownMenuGroup>
          <DropdownMenuItem render={<Link to="/settings/account" />}>
            <UserIcon />
            Account
          </DropdownMenuItem>

          {user.role === "admin" && (
            <DropdownMenuItem render={<Link to="/admin" />}>
              <ShieldIcon />
              Admin
            </DropdownMenuItem>
          )}
        </DropdownMenuGroup>
        <DropdownMenuSeparator />
        <DropdownMenuItem onClick={() => signOutFn()}>
          <LogOutIcon />
          Log out
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
