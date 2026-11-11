-- 订单记录实际收款渠道：易支付（ezpay）或支付宝、微信支付、Stripe 官方接口。
-- "pid" 列沿用为收款方标识：EZpay 商户号、支付宝 app_id、微信支付 mchid、Stripe Checkout Session ID。
ALTER TABLE "orders" ADD COLUMN IF NOT EXISTS "provider" TEXT NOT NULL DEFAULT 'ezpay';
ALTER TABLE "orders" ADD CONSTRAINT "ordersProviderValid" CHECK ("provider" IN ('ezpay', 'alipay', 'wechatPay', 'stripe'));
ALTER TABLE "orders" ADD CONSTRAINT "ordersPayTypeValid" CHECK ("payType" IN ('alipay', 'wxpay', 'stripe'));
