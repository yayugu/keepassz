import { describe, expect, it } from "vitest";
import { normalizeLoginUrl, suggestSiteTitle } from "../src/shared/site-title";

describe("suggestSiteTitle", () => {
  it("recovers brand casing and spacing from <title> via domain matching", () => {
    expect(suggestSiteTitle({
      url: "https://stackoverflow.com/users/login",
      title: "Log In - Stack Overflow",
    })).toBe("Stack Overflow");

    expect(suggestSiteTitle({
      url: "https://github.com/login",
      title: "Sign in to GitHub · GitHub",
    })).toBe("GitHub");

    expect(suggestSiteTitle({
      url: "https://member.bookwalker.jp/app/03/login",
      title: "ログイン｜電子書籍ストア - BOOK☆WALKER",
    })).toBe("BOOK☆WALKER");

    expect(suggestSiteTitle({
      url: "https://www.dr.com.tr/login",
      title: "Giriş | D&R",
    })).toBe("D&R");

    expect(suggestSiteTitle({
      url: "https://www.hbomax.com/login",
      title: "\u2066\u2068Sign In\u2069 • \u2068HBO Max\u2069\u2069",
    })).toBe("HBO Max");

    expect(suggestSiteTitle({
      url: "https://www.creema.jp/user/login",
      title: "ログイン｜Creema(クリーマ)｜ハンドメイド・手仕事のマーケットプレイス-販売・購入",
    })).toBe("Creema");

    expect(suggestSiteTitle({
      url: "https://rubygems.org/sign_in",
      title: "Sign in | RubyGems.org | your community gem host",
    })).toBe("RubyGems");

    expect(suggestSiteTitle({
      url: "https://atcoder.jp/login",
      title: "ログイン - AtCoder",
    })).toBe("AtCoder");

    expect(suggestSiteTitle({
      url: "https://accounts.dmm.com/login",
      title: "ログイン - DMM.com",
    })).toBe("DMM");
  });

  it("handles domain hacks like lobste.rs and linktr.ee", () => {
    expect(suggestSiteTitle({
      url: "https://lobste.rs/login",
      title: "Login | Lobsters",
    })).toBe("Lobsters");

    expect(suggestSiteTitle({
      url: "https://linktr.ee/login",
      title: "Log In or Sign Up | Linktree",
    })).toBe("Linktree");
  });

  it("trusts clean site-name meta tags and rejects noisy/SEO/vendor ones", () => {
    expect(suggestSiteTitle({
      url: "https://acmicpc.net/login",
      title: "로그인",
      ogSiteName: "Baekjoon Online Judge",
    })).toBe("Baekjoon Online Judge");

    expect(suggestSiteTitle({
      url: "https://coconala.com/login",
      title: "ログイン | ココナラ",
      ogSiteName: "ココナラ",
    })).toBe("ココナラ");

    expect(suggestSiteTitle({
      url: "https://www.furusato-tax.jp/login",
      title: "ログイン｜ふるさとチョイス - ふるさと納税サイト",
      ogSiteName: "ふるさとチョイス",
    })).toBe("ふるさとチョイス");

    expect(suggestSiteTitle({
      url: "https://dev.to/enter",
      title: "Welcome! - DEV Community",
      applicationName: "dev.to",
    })).toBe("dev.to");

    // Reject URL in og:site_name -> recover from title
    expect(suggestSiteTitle({
      url: "https://miro.com/login/",
      title: "Log in | Miro",
      ogSiteName: "https://miro.com/",
    })).toBe("Miro");

    // Reject SEO tagline in og:site_name -> recover brand from it or title
    expect(suggestSiteTitle({
      url: "https://dashboard.render.com/login",
      title: "Login",
      ogSiteName: "Cloud Application Hosting for Developers | Render",
    })).toBe("Render");

    // Reject internal build codename and third-party auth vendor name
    expect(suggestSiteTitle({
      url: "https://ipoteka.alfabank.ru/login",
      title: "Вход",
      applicationName: "lkz-frontend",
    })).toBe("Alfabank");

    expect(suggestSiteTitle({
      url: "https://auth.mediahuis.com/login",
      title: "Login | Mediahuis",
      applicationName: "FusionAuth",
    })).toBe("Mediahuis");

    // Reject Mastodon hosted-on boilerplate
    expect(suggestSiteTitle({
      url: "https://mstdn.jp/auth/sign_in",
      title: "ログイン - mstdn.jp",
      ogSiteName: "Mastodon hosted on mstdn.jp",
    })).toBe("Mstdn");
  });

  it("extracts non-Latin and alternate brand names from structured auth titles", () => {
    expect(suggestSiteTitle({
      url: "https://account.nicovideo.jp/spa/login/index.html",
      title: "ログイン - ニコニコ",
    })).toBe("ニコニコ");

    expect(suggestSiteTitle({
      url: "https://ssl.kakaku.com/auth/id/login.asp",
      title: "ログイン - 価格.com",
    })).toBe("価格.com");

    expect(suggestSiteTitle({
      url: "https://grp01.id.rakuten.co.jp/rms/nid/vc?__event=login",
      title: "【楽天】ログイン",
    })).toBe("楽天");

    expect(suggestSiteTitle({
      url: "https://www.deal.matsui.co.jp/ITS/login/MemberLogin.jsp",
      title: "お客様サイト(クラシック/日本株) ログイン | 松井証券",
      ogSiteName: "【松井証券】ネット証券/日本株(現物・信用)・米国株・投資信託・FXの証券会社",
    })).toBe("松井証券");

    expect(suggestSiteTitle({
      url: "https://www.npmjs.com/login",
      title: "npm | Sign In",
    })).toBe("npm");

    expect(suggestSiteTitle({
      url: "https://www.disneyplus.com/login",
      title: "Login to Disney+ | Login or Signup",
    })).toBe("Disney+");

    expect(suggestSiteTitle({
      url: "https://www.vle.cam.ac.uk/login/index.php",
      title: "Log in to the site | Moodle",
    })).toBe("Moodle");
  });

  it("falls back cleanly to PSL domain when titles are generic, empty, or polluted", () => {
    expect(suggestSiteTitle({
      url: "https://www.amazon.co.jp/ax/claim?arb=cb65927e",
      title: "サインイン",
    })).toBe("Amazon");

    expect(suggestSiteTitle({
      url: "https://login.docker.com/u/login/identifier?state=abc",
      title: "",
    })).toBe("Docker");

    expect(suggestSiteTitle({
      url: "https://mylogin.aruba.it/auth/realms/aruba",
      title: "Area clienti",
    })).toBe("Aruba");

    expect(suggestSiteTitle({
      url: "https://accounts.firefox.com/",
      title: "\u2068Anmelden oder Konto erstellen\u2069 – \u2068Mozilla-Konten\u2069",
    })).toBe("Firefox");

    // Reject promotional CJK tagline and fall back to PSL domain
    expect(suggestSiteTitle({
      url: "https://www.nitori-net.jp/ec/login",
      title: "ログイン | ニトリネット【公式】 家具・インテリア通販",
    })).toBe("Nitori Net");

    // Lowercase domain in title (not intentional lowercase brand) -> Title Case
    expect(suggestSiteTitle({
      url: "https://www.akakce.com/hesabim/giris",
      title: "akakce.com Giriş",
    })).toBe("Akakce");
  });

  it("identifies multi-tenant SaaS, IdP, and PSL private-suffix hosts clearly", () => {
    expect(suggestSiteTitle({
      url: "https://uchicago.okta.com/login/login.htm",
      title: "UChicago - Sign In",
    })).toBe("UChicago (Okta)");

    expect(suggestSiteTitle({
      url: "https://monashuni.okta.com/",
      title: "Monash University - Sign In",
    })).toBe("Monash University (Okta)");

    expect(suggestSiteTitle({
      url: "https://growthbook.auth0.com/u/login",
      title: "Welcome to GrowthBook - Sign in or register",
    })).toBe("GrowthBook (Auth0)");

    expect(suggestSiteTitle({
      url: "https://forrprod.auth0.com/login",
      title: "Welcome - Forrester",
    })).toBe("Forrester (Auth0)");

    expect(suggestSiteTitle({
      url: "https://acme.slack.com/",
      title: "Sign in to Acme | Slack",
      ogSiteName: "Slack",
    })).toBe("Acme (Slack)");

    expect(suggestSiteTitle({
      url: "https://my-team.atlassian.net/login",
      title: "Log in to continue - Log in with Atlassian account",
    })).toBe("My Team (Atlassian)");

    expect(suggestSiteTitle({
      url: "https://acme.my.salesforce.com/",
      title: "Login | Salesforce",
    })).toBe("Acme (Salesforce)");

    expect(suggestSiteTitle({
      url: "https://nokiab2b.b2clogin.com/login",
      title: "Welcome to NOKIA",
    })).toBe("NOKIA (Microsoft)");

    expect(suggestSiteTitle({
      url: "https://foo.github.io/admin",
      title: "Login",
    })).toBe("Foo (GitHub)");

    expect(suggestSiteTitle({
      url: "https://my-app.vercel.app/login",
      title: "MyApp - Sign In",
    })).toBe("MyApp (Vercel)");

    // Generic auth subdomains on multi-tenant / private suffixes stay as the platform itself
    expect(suggestSiteTitle({
      url: "https://login.okta.com/",
      title: "Log in to your Okta org",
    })).toBe("Okta");

    expect(suggestSiteTitle({
      url: "https://sso.myfritz.net/",
      title: "Logging into MyFRITZ!Net",
      applicationName: "MyFRITZ!Net",
    })).toBe("MyFRITZ!Net");
  });

  it("preserves domain context for auth-word government domains and self-hosted IP/localhost apps", () => {
    expect(suggestSiteTitle({
      url: "https://login.gov/",
      title: "Sign in",
    })).toBe("Login.gov");

    expect(suggestSiteTitle({
      url: "https://access.login.nhs.uk/",
      title: "Log In",
    })).toBe("Login.nhs.uk");

    expect(suggestSiteTitle({
      url: "https://signin.account.gov.uk/sign-in",
      title: "Enter your email address to sign in",
    })).toBe("Account.gov.uk");

    expect(suggestSiteTitle({
      url: "http://192.168.1.10:3000/login",
      title: "Grafana",
    })).toBe("Grafana");

    expect(suggestSiteTitle({
      url: "http://localhost:8080/login",
      title: "Sign in · Portainer",
    })).toBe("Portainer");

    expect(suggestSiteTitle({
      url: "http://localhost:3000/login",
      title: "Login",
    })).toBe("localhost:3000");

    expect(suggestSiteTitle({
      url: "http://192.168.1.1:8080/admin",
      title: "",
    })).toBe("192.168.1.1:8080");
  });
});

describe("normalizeLoginUrl", () => {
  it("strips transient auth paths, query params, and fragments", () => {
    expect(normalizeLoginUrl("https://www.amazon.co.jp/ax/claim?arb=cb65927e#top"))
      .toBe("https://www.amazon.co.jp");
    expect(normalizeLoginUrl("https://login.docker.com/u/login/identifier?state=hKFo2S"))
      .toBe("https://login.docker.com");
    expect(normalizeLoginUrl("http://localhost:3000/auth/login?next=/"))
      .toBe("http://localhost:3000");
    expect(normalizeLoginUrl("https://github.com:443/login"))
      .toBe("https://github.com");
  });
});
