import { createContext, useContext, useEffect, useRef } from "react";

export interface ListNav {
  next: () => void;
  prev: () => void;
  open?: () => void;
  /** 返回 true 表示已处理并阻止默认滚动行为 */
  peek?: () => boolean;
}

export type RegisterListNav = (nav: ListNav | null) => void;

export const ListNavContext = createContext<RegisterListNav>(() => undefined);

/** 当前挂载的列表视图向全局键盘注册导航回调（写入可变 ref，不触发额外重渲染）。 */
export function useListNav(nav: ListNav | null) {
  const register = useContext(ListNavContext);
  const navRef = useRef(nav);
  navRef.current = nav;

  useEffect(() => {
    register({
      next: () => navRef.current?.next(),
      prev: () => navRef.current?.prev(),
      open: () => navRef.current?.open?.(),
      peek: () => navRef.current?.peek?.() ?? false,
    });
    return () => register(null);
  });
}
