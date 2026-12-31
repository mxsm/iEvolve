import { useLayoutEffect, useRef, type ReactNode } from 'react';
import './section-frame.css';

type Props = {
  page: string;
  title: string;
  action?: ReactNode;
  navigation: ReactNode;
  aside?: ReactNode;
  children: ReactNode;
};

export function SectionFrame({ page, title, action, navigation, aside, children }: Props) {
  const scroll = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => { if (scroll.current) scroll.current.scrollTop = 0; }, [page]);
  return <div ref={scroll} className="section-window scroll">
    <div className="section-wrap">
      <div className="section-heading">
        <h1>{title}</h1>
        {action}
      </div>
      <div className="section-links">{navigation}{aside}</div>
      {children}
    </div>
  </div>;
}
