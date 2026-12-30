import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Modal } from "../Common";

afterEach(cleanup);

describe("Modal", () => {
  it("渲染标题与内容并在确定/取消时回调", () => {
    const onOk = vi.fn();
    const onCancel = vi.fn();
    render(
      <Modal title="确认操作" okLabel="执行" onOk={onOk} onCancel={onCancel}>
        <p>危险操作说明</p>
      </Modal>,
    );
    expect(screen.getByText("确认操作")).toBeTruthy();
    expect(screen.getByText("危险操作说明")).toBeTruthy();
    fireEvent.click(screen.getByText("执行"));
    expect(onOk).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByText("取消"));
    expect(onCancel).toHaveBeenCalledTimes(1);
  });

  it("okDisabled 时确定按钮禁用", () => {
    render(
      <Modal title="t" okLabel="执行" okDisabled onOk={() => undefined} onCancel={() => undefined}>
        <p>x</p>
      </Modal>,
    );
    expect((screen.getByText("执行") as HTMLButtonElement).disabled).toBe(true);
  });
});
