import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { useUiStore } from "../state/ui";
import { RetentionPanel } from "./RetentionPanel";

afterEach(() => {
  clearMocks();
});

describe("RetentionPanel", () => {
  it("shows the retention and saves a new one", async () => {
    const saved: unknown[] = [];
    mockIPC((command, args) => {
      if (command === "get_history_retention") {
        return 90;
      }
      saved.push(args);
      return null;
    });
    render(<RetentionPanel />);

    const field = await screen.findByLabelText("Durée de conservation, en jours");
    expect((field as HTMLInputElement).value).toBe("90");
    await userEvent.clear(field);
    await userEvent.type(field, "30");
    await userEvent.click(screen.getByRole("button", { name: "Enregistrer" }));

    await waitFor(() => expect(saved).toEqual([{ days: 30 }]));
    expect(useUiStore.getState().toasts[0]?.messageKey).toBe("settings.history.saved");
  });

  it("refuses a duration out of range", async () => {
    const saved: unknown[] = [];
    mockIPC((command, args) => {
      if (command === "get_history_retention") {
        return 90;
      }
      saved.push(args);
      return null;
    });
    render(<RetentionPanel />);

    const field = await screen.findByLabelText("Durée de conservation, en jours");
    await userEvent.clear(field);
    await userEvent.type(field, "0");
    await userEvent.click(screen.getByRole("button", { name: "Enregistrer" }));

    expect(screen.getByText("Saisissez un nombre de jours entre 1 et 3 650.")).toBeTruthy();
    expect(saved).toEqual([]);
  });
});
